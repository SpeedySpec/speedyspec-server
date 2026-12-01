//! query.php's old-slug redirect and random-content functions against WordPress 7.2-RC2's recording
//! (compat/query-functions) and PHP 8.5's CLI.

mod support;

use std::collections::BTreeMap;

use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_query::php_builtins::call;
use speedyspec_wp_query_contracts::{QueryError, QueryState};
use support::fn_replay::{FnCheck, FnGroup, replay_functions};
use support::fn_site::FnWorld;
use support::run::{Answer, CacheCall, Statement};
use support::site::SiteStrings;
use support::{assoc, s};

/// The replayed steps of `group`: each must match, exactly `replayed` of them run (so a step that starts being
/// skipped fails the test), and the skips are exactly `skipped`, by reason (so a step that moves from one reason to
/// another fails it too).
fn assert_group(group: FnGroup, replayed: usize, skipped: &[(&str, usize)]) {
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
    assert_eq!(
        skips,
        skipped.iter().copied().collect::<BTreeMap<_, _>>(),
        "the {group:?} steps skipped, by reason"
    );
}

// ---- Task 4: wp_old_slug_redirect() ----

#[test]
fn old_slug_matches_recording() {
    assert_group(
        FnGroup::OldSlug,
        61,
        &[("a subclass's override (Task 8)", 3)],
    );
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

/// A 404 on `name` with the extra `vars`, whose old slug is post 100.
fn old_slug_404(world: &FnWorld, vars: Vec<(&str, PhpValue)>) -> QueryState {
    let mut pairs = vec![("name", s("old"))];
    pairs.extend(vars);
    let mut state = QueryState {
        query_vars: Some(assoc(pairs)),
        ..QueryState::default()
    };
    state.flags.is_404 = Some(PhpValue::Bool(true));
    world.wpdb.expect(vec![Statement {
        sql: b"SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'old'".to_vec(),
        answer: Answer::Col(vec![PhpValue::Int(100)]),
        unstable: false,
    }]);
    world.capture.borrow_mut().take();
    state
}

/// `get_query_var( 'paged' ) > 1` is PHP's `>`: a NAN `paged` is not more than 1 (where `<=>` answers 1), so the
/// link has no `page/` tail; a 2 has one.
#[test]
fn old_slug_paged_is_php_greater_than() {
    let world = FnWorld::new();
    let this = world.loop_api.native(to_hook_value(&s("q")));
    for (paged, paged_tail) in [(PhpValue::Float(f64::NAN), false), (PhpValue::Int(2), true)] {
        let mut state = old_slug_404(&world, vec![("paged", paged.clone())]);
        let redirected = world
            .redirect
            .old_slug_redirect(Some((&this, &mut state)))
            .unwrap();
        assert!(redirected, "{paged:?} redirects");
        let captured = world.capture.borrow().clone().expect("a redirect");
        let Some(PhpValue::Str(location)) = support::parse::field(&captured, "location") else {
            panic!("a location: {captured:?}");
        };
        let page = location.windows(5).any(|w| w == b"page/");
        assert_eq!(
            (page, location.ends_with(b"/page/2")),
            (paged_tail, paged_tail),
            "{paged:?}: {}",
            String::from_utf8_lossy(location)
        );
    }
}

/// `trailingslashit( $link )` is `rtrim()`'s: a permalink that is an array is its `TypeError`, not `"Array/"`.
#[test]
fn old_slug_array_link_is_rtrims_type_error() {
    let world = FnWorld::new();
    let this = world.loop_api.native(to_hook_value(&s("q")));
    *world.links.permalink_value.borrow_mut() = Some(assoc(vec![("0", s("x"))]));
    let mut state = old_slug_404(&world, vec![("paged", PhpValue::Int(2))]);
    let answer = world.redirect.old_slug_redirect(Some((&this, &mut state)));
    assert!(
        matches!(&answer, Err(QueryError::Type(m)) if m == "rtrim(): Argument #1 ($string) must be of type string, array given"),
        "{answer:?}"
    );
    assert!(world.capture.borrow().is_none(), "no redirect");
}

/// `_find_post_by_old_date()` tests `(int) $wpdb->get_var( $query )`: a `"0.0"` answer is 0, so the old-slug-and-date
/// statement runs and its id is the answer.
#[test]
fn old_date_tests_the_int_cast() {
    let world = FnWorld::new();
    let this = world.loop_api.native(to_hook_value(&s("q")));
    let mut state = QueryState {
        query_vars: Some(assoc(vec![
            ("name", s("foo")),
            ("year", PhpValue::Int(2016)),
        ])),
        ..QueryState::default()
    };
    world.wpdb.expect(vec![
        Statement {
            sql: b"SELECT post_id FROM wp_postmeta AS pm_date, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_date' AND post_name = 'foo' AND YEAR(pm_date.meta_value) = 2016".to_vec(),
            answer: Answer::Col(vec![s("0.0")]),
            unstable: false,
        },
        Statement {
            sql: b"SELECT ID FROM wp_posts, wp_postmeta AS pm_slug, wp_postmeta AS pm_date WHERE ID = pm_slug.post_id AND ID = pm_date.post_id AND post_type = 'post' AND pm_slug.meta_key = '_wp_old_slug' AND pm_slug.meta_value = 'foo' AND pm_date.meta_key = '_wp_old_date' AND YEAR(pm_date.meta_value) = 2016".to_vec(),
            answer: Answer::Col(vec![PhpValue::Int(7)]),
            unstable: false,
        },
    ]);
    let id = world
        .redirect
        .find_post_by_old_date(Some((&this, &mut state)), &s("post"))
        .unwrap();
    assert_eq!(id, 7);
    assert_eq!(world.wpdb.ran.borrow().len(), 2, "both statements ran");
}

// ---- Task 5: random content ----

#[test]
fn random_content_matches_recording() {
    assert_group(
        FnGroup::Random,
        304,
        &[("a subclass's override (Task 8)", 13)],
    );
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

/// `$this` as a subclass whose `get()` override changes `$this->request` when it is asked for `random_sample_ids`,
/// the `get()` just after `posts_pre_query()` escapes the request (L1646): every other step is WordPress's, in Rust.
struct ChangesRequest<'a> {
    inner: speedyspec_wp_query::NativeQuery<'a>,
    changed: PhpValue,
}

mod changes_request {
    use speedyspec_php_serialize::PhpValue;
    use speedyspec_wp_hooks_contracts::HookValue;
    use speedyspec_wp_query::{QueryThis, VarsRef};
    use speedyspec_wp_query_contracts::{QueryError, QueryState};

    use super::ChangesRequest;

    impl QueryThis for ChangesRequest<'_> {
        fn owner(&self) -> HookValue {
            self.inner.owner()
        }
        fn before_hook(
            &self,
            state: &QueryState,
            given: Option<&PhpValue>,
        ) -> Result<(), QueryError> {
            self.inner.before_hook(state, given)
        }
        fn after_hook(
            &self,
            state: &mut QueryState,
            given: Option<&mut PhpValue>,
        ) -> Result<(), QueryError> {
            self.inner.after_hook(state, given)
        }
        fn lend_state(&self, state: &mut QueryState) {
            self.inner.lend_state(state);
        }
        fn reclaim_state(&self, state: &mut QueryState) -> Result<(), QueryError> {
            self.inner.reclaim_state(state)
        }
        fn init(&self, state: &mut QueryState) -> Result<(), QueryError> {
            self.inner.init(state)
        }
        fn fill_query_vars(
            &self,
            state: &mut QueryState,
            query_vars: &PhpValue,
        ) -> Result<PhpValue, QueryError> {
            self.inner.fill_query_vars(state, query_vars)
        }
        fn parse_tax_query(
            &self,
            state: &mut QueryState,
            vars: VarsRef<'_>,
        ) -> Result<(), QueryError> {
            self.inner.parse_tax_query(state, vars)
        }
        fn is_main_query(&self, state: &mut QueryState) -> Result<bool, QueryError> {
            self.inner.is_main_query(state)
        }
        fn set_404(&self, state: &mut QueryState) -> Result<(), QueryError> {
            self.inner.set_404(state)
        }
        fn get(
            &self,
            state: &mut QueryState,
            query_var: &PhpValue,
            default_value: Option<&PhpValue>,
        ) -> Result<PhpValue, QueryError> {
            if *query_var == PhpValue::Str(b"random_sample_ids".to_vec()) {
                state.request = Some(self.changed.clone());
            }
            self.inner.get(state, query_var, default_value)
        }
        fn parse_search_terms(
            &self,
            state: &mut QueryState,
            terms: &PhpValue,
        ) -> Result<PhpValue, QueryError> {
            self.inner.parse_search_terms(state, terms)
        }
        fn get_search_stopwords(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
            self.inner.get_search_stopwords(state)
        }
        fn parse_query(
            &self,
            state: &mut QueryState,
            query: Option<&PhpValue>,
        ) -> Result<(), QueryError> {
            self.inner.parse_query(state, query)
        }
        fn get_queried_object(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
            self.inner.get_queried_object(state)
        }
        fn meta_clauses(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
            self.inner.meta_clauses(state)
        }
        fn tax_queries(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
            self.inner.tax_queries(state)
        }
        fn tax_queried_terms(&self, state: &mut QueryState) -> Result<PhpValue, QueryError> {
            self.inner.tax_queried_terms(state)
        }
        fn conditional(
            &self,
            state: &mut QueryState,
            name: &str,
            args: &[PhpValue],
        ) -> Result<PhpValue, QueryError> {
            self.inner.conditional(state, name, args)
        }
        fn is_random(&self, state: &mut QueryState) -> Result<bool, QueryError> {
            self.inner.is_random(state)
        }
        fn is_tax(&self, state: &mut QueryState, args: &[PhpValue]) -> Result<bool, QueryError> {
            self.inner.is_tax(state, args)
        }
        fn is_search(&self, state: &mut QueryState) -> Result<bool, QueryError> {
            self.inner.is_search(state)
        }
        fn is_this(&self, value: &PhpValue) -> bool {
            self.inner.is_this(value)
        }
    }
}

/// The first lookup runs the request `posts_pre_query()` escaped at its top (L1645), even where a `get()` after it
/// changed `$this->request`; the second and third, and the new pool, read `$this->request` again (L1713, L1748), and
/// the pool's key stays the first request's.
#[test]
fn pool_first_lookup_uses_the_escaped_request() {
    use speedyspec_php_serialize::from_hook_value;
    use speedyspec_wp_hooks_contracts::HookValue;
    use speedyspec_wp_object_cache_contracts::ObjectCache;
    use support::list;

    const REQUEST: &str = "SELECT   wp_posts.ID FROM wp_posts WHERE 1=1  AND wp_posts.post_password = '' AND wp_posts.post_type = 'post' AND wp_posts.ID IN (3,5) ";
    let changed = format!("{REQUEST}AND 2=2 ");
    let resample = changed.replace(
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
        changed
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
    let world = FnWorld::new();
    let now = world.clock.now.get();
    let group = HookValue::Str("random-content".into());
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
    world.wpdb.expect(vec![support::run::Statement {
        sql: pool_sql.as_bytes().to_vec(),
        answer: support::run::Answer::Ids(vec![94, 3]),
        unstable: false,
    }]);
    world.random.reset(20_261_201);
    *world.request.method.borrow_mut() = Some(b"GET".to_vec());
    *world.request.main.borrow_mut() = HookValue::Str("main".into());
    let this = ChangesRequest {
        inner: world.loop_api.native(HookValue::Str("main".into())),
        changed: s(&changed),
    };
    let mut state = QueryState {
        query_vars: Some(assoc(vec![
            ("post_type", list(vec![s("post")])),
            (
                "random_sample_ids",
                list(vec![PhpValue::Int(3), PhpValue::Int(5)]),
            ),
        ])),
        request: Some(s(REQUEST)),
        ..QueryState::default()
    };
    state.flags.is_random = Some(true);
    let answer = world
        .random_content
        .posts_pre_query(PhpValue::Null, &this, &mut state)
        .unwrap();
    assert_eq!(
        support::loop_replay::base_plain(&answer),
        s("WP_Post:3"),
        "the answer"
    );
    let ran: Vec<String> = world
        .wpdb
        .ran
        .borrow()
        .iter()
        .map(|q| String::from_utf8_lossy(q).into_owned())
        .collect();
    assert_eq!(
        ran,
        vec![REQUEST.to_owned(), resample.clone(), resample, pool_sql],
        "the first lookup runs the request escaped at the top; the rest read it again"
    );
    let held = world
        .cache
        .peek(&HookValue::Str(key), &group)
        .map(|v| from_hook_value(&v).unwrap());
    assert_eq!(
        held,
        Some(assoc(vec![
            ("post_ids", list(vec![PhpValue::Int(94), PhpValue::Int(3)])),
            ("expires", PhpValue::Int(now + 600)),
        ])),
        "the pool, at the first request's key"
    );
}

/// `wp_random_content_pre_get_posts()` adds the vars it sets in RC2's order (L1418-L1427): a PHP array is ordered,
/// and `get_posts()` hashes it with `md5( serialize() )`. The recording's steps start from the vars the call left,
/// which already hold every key, so this pins the order on vars that hold none of them.
#[test]
fn pre_get_posts_var_order() {
    use speedyspec_wp_hooks_contracts::HookValue;
    use speedyspec_wp_object_cache_contracts::ObjectCache;

    let world = FnWorld::new();
    world.cache.flush();
    world
        .cache
        .set(
            &HookValue::Str("max_post_id".into()),
            HookValue::Int(20),
            &HookValue::Str("random-content".into()),
            0,
        )
        .unwrap();
    world.random.reset(20_261_201);
    *world.request.method.borrow_mut() = Some(b"GET".to_vec());
    *world.request.main.borrow_mut() = HookValue::Str("main".into());
    let this = world.loop_api.native(HookValue::Str("main".into()));
    let mut state = QueryState {
        query_vars: Some(assoc(vec![("random", s("1"))])),
        ..QueryState::default()
    };
    state.flags.is_random = Some(true);
    world
        .random_content
        .pre_get_posts(&this, &mut state)
        .unwrap();
    let PhpValue::Array(vars) = state.query_vars.unwrap() else {
        unreachable!()
    };
    let keys: Vec<String> = vars.iter().map(|(k, _)| format!("{k:?}")).collect();
    let want: Vec<String> = [
        "random",
        "post_type",
        "post_status",
        "has_password",
        "random_sample_ids",
        "ignore_sticky_posts",
        "no_found_rows",
        "update_post_meta_cache",
        "update_post_term_cache",
        "suppress_filters",
    ]
    .iter()
    .map(|k| {
        format!(
            "{:?}",
            speedyspec_php_serialize::PhpKey::Str(k.as_bytes().to_vec())
        )
    })
    .collect();
    assert_eq!(keys, want, "the vars' order");
}

// ---- Task 6: the get_posts() family ----

#[test]
fn family_matches_recording() {
    assert_group(FnGroup::Family, 137, &[("a PHP global reader (Task 8)", 1)]);
}

/// `get_posts()`'s argument shaping (post.php L2678-L2729): `include` sets `post__in` and `posts_per_page` to its
/// count (and wins over `exclude`), `exclude` sets `post__not_in`, an attachment's empty status is `inherit`,
/// `numberposts` 0 leaves `posts_per_page` unset, `category` becomes `cat`, a string is parsed, and the defaults come
/// first in RC2's order with `ignore_sticky_posts` and `no_found_rows` last.
#[test]
fn get_posts_args_defaults() {
    use support::list;
    let world = FnWorld::new();
    let args = |given: PhpValue| world.family.get_posts_args(&given).unwrap();
    let get = |value: &PhpValue, name: &str| support::parse::field(value, name).cloned();
    let keys = |value: &PhpValue| -> Vec<String> {
        support::parse::entries(value)
            .iter()
            .map(|(k, _)| match k {
                speedyspec_php_serialize::PhpKey::Str(s) => String::from_utf8_lossy(s).into_owned(),
                speedyspec_php_serialize::PhpKey::Int(i) => i.to_string(),
            })
            .collect()
    };
    let ints = |v: &[i64]| list(v.iter().map(|i| PhpValue::Int(*i)).collect());

    let plain = args(PhpValue::Null);
    assert_eq!(
        keys(&plain),
        [
            "numberposts",
            "category",
            "orderby",
            "order",
            "include",
            "exclude",
            "meta_key",
            "meta_value",
            "post_type",
            "suppress_filters",
            "post_status",
            "posts_per_page",
            "ignore_sticky_posts",
            "no_found_rows",
        ]
    );
    assert_eq!(get(&plain, "post_status"), Some(s("publish")));
    assert_eq!(get(&plain, "posts_per_page"), Some(PhpValue::Int(5)));
    assert_eq!(
        get(&plain, "ignore_sticky_posts"),
        Some(PhpValue::Bool(true))
    );
    assert_eq!(get(&plain, "no_found_rows"), Some(PhpValue::Bool(true)));

    let included = args(assoc(vec![
        ("include", s("3, 1,3")),
        ("exclude", ints(&[9])),
        ("posts_per_page", PhpValue::Int(50)),
    ]));
    assert_eq!(get(&included, "post__in"), Some(ints(&[3, 1])));
    assert_eq!(get(&included, "posts_per_page"), Some(PhpValue::Int(2)));
    assert_eq!(get(&included, "post__not_in"), None);

    let excluded = args(assoc(vec![("exclude", s("1,2"))]));
    assert_eq!(get(&excluded, "post__not_in"), Some(ints(&[1, 2])));
    assert_eq!(get(&excluded, "post__in"), None);

    let attachment = args(assoc(vec![("post_type", s("attachment"))]));
    assert_eq!(get(&attachment, "post_status"), Some(s("inherit")));
    let kept = args(assoc(vec![
        ("post_type", s("attachment")),
        ("post_status", s("any")),
    ]));
    assert_eq!(get(&kept, "post_status"), Some(s("any")));

    let none = args(assoc(vec![("numberposts", PhpValue::Int(0))]));
    assert_eq!(get(&none, "posts_per_page"), None);
    let own = args(assoc(vec![
        ("numberposts", PhpValue::Int(3)),
        ("posts_per_page", PhpValue::Int(7)),
    ]));
    assert_eq!(get(&own, "posts_per_page"), Some(PhpValue::Int(7)));

    let category = args(assoc(vec![("category", PhpValue::Int(5))]));
    assert_eq!(get(&category, "cat"), Some(PhpValue::Int(5)));
    assert_eq!(get(&plain, "cat"), None);

    // `array_merge()` renumbers an int key after the defaults' string keys.
    let numbered = args(PhpValue::Array(vec![(
        speedyspec_php_serialize::PhpKey::Int(7),
        s("x"),
    )]));
    let numbered_keys = support::parse::entries(&numbered);
    assert!(numbered_keys.contains(&(speedyspec_php_serialize::PhpKey::Int(0), s("x"))));
    assert!(
        !numbered_keys
            .iter()
            .any(|(k, _)| *k == speedyspec_php_serialize::PhpKey::Int(7))
    );

    let parsed = args(s("numberposts=2&post_type=page"));
    assert_eq!(get(&parsed, "posts_per_page"), Some(s("2")));
    assert_eq!(get(&parsed, "post_type"), Some(s("page")));
}

/// `wp_parse_list()` against PHP 8.5 on 600 seeded inputs: separator runs at either end and between, ints, floats,
/// bools and null as their text, arrays filtered to their scalars with their keys, a `Stringable` its text and any
/// other object the `preg_split()` subject's `TypeError`.
#[test]
fn wp_parse_list_matches_php_cli() {
    let cases = fixture("wp_parse_list");
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let mut errors = 0;
    for case in &cases {
        let x = support::parse::arg(&case["x"]);
        let parsed = call(&SiteStrings, "wp_parse_list", std::slice::from_ref(&x));
        match case.get("error") {
            Some(_) => {
                errors += 1;
                let message = case["message"].as_str().unwrap();
                assert!(
                    matches!(&parsed, Err(speedyspec_wp_query_contracts::QueryError::Type(m)) if m == message),
                    "{case}: {parsed:?}"
                );
            }
            None => assert_eq!(
                parsed.unwrap(),
                support::parse::arg(&case["list"]),
                "{case}"
            ),
        }
    }
    assert!(errors > 0 && errors < cases.len());
}

/// `get_pages()`'s `WP_Query` arguments as the `get_pages_query_args` filter sees them (post.php L6811-L6905):
/// `include` drops `post__not_in` and the meta arguments and sets `post__in`; `authors` are IDs, or logins looked
/// up (an unknown one skipped); an array `parent` is `post_parent__in` by `absint`, a `parent` of 0 or more
/// `post_parent`; the sort columns are `orderby` keys of `sort_order`, `_gmt` dropped; `number` is `posts_per_page`.
#[test]
fn get_pages_query_args() {
    use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
    use support::list;
    let world = FnWorld::new();
    world
        .users
        .added
        .borrow_mut()
        .push((9, "author1".to_owned()));
    let seen: std::rc::Rc<std::cell::RefCell<Vec<PhpValue>>> = Default::default();
    let kept = seen.clone();
    world
        .hooks
        .add_filter(
            &HookName::from("get_pages_query_args"),
            Callback::rust("capture", move |args: &[HookValue]| {
                kept.borrow_mut()
                    .push(speedyspec_php_serialize::from_hook_value(&args[0]).unwrap());
                Ok(args[0].clone())
            }),
            &HookValue::Int(10),
            2,
        )
        .unwrap();
    let query_args = |given: Vec<(&str, PhpValue)>| {
        world.wpdb.expect(Vec::new());
        world.family.get_pages(&assoc(given)).unwrap();
        seen.borrow_mut().pop().expect("the filter ran")
    };
    let get = |value: &PhpValue, name: &str| support::parse::field(value, name).cloned();
    let ints = |v: &[i64]| list(v.iter().map(|i| PhpValue::Int(*i)).collect());

    let included = query_args(vec![
        ("include", s("31,30")),
        ("exclude", s("5")),
        ("meta_key", s("k")),
    ]);
    assert_eq!(get(&included, "post__in"), Some(ints(&[31, 30])));
    for gone in ["post__not_in", "meta_key", "meta_value"] {
        assert_eq!(get(&included, gone), None, "{gone}");
    }
    let excluded = query_args(vec![("exclude", s("5")), ("meta_key", s("k"))]);
    assert_eq!(get(&excluded, "post__not_in"), Some(ints(&[5])));
    assert_eq!(get(&excluded, "meta_key"), Some(s("k")));

    let authors = query_args(vec![("authors", s("author1, 3, nobody"))]);
    assert_eq!(get(&authors, "author__in"), Some(ints(&[9, 3])));

    let parents = query_args(vec![("parent", list(vec![s("4"), PhpValue::Int(-2)]))]);
    assert_eq!(get(&parents, "post_parent__in"), Some(ints(&[4, 2])));
    assert_eq!(get(&parents, "post_parent"), None);
    let top = query_args(vec![("parent", PhpValue::Int(0))]);
    assert_eq!(get(&top, "post_parent"), Some(PhpValue::Int(0)));
    let any = query_args(vec![]);
    assert_eq!(get(&any, "post_parent"), None);

    let sorted = query_args(vec![
        ("sort_column", s("menu_order, post_modified_gmt")),
        ("sort_order", s("DESC")),
        ("number", s("3")),
    ]);
    assert_eq!(
        get(&sorted, "orderby"),
        Some(assoc(vec![
            ("menu_order", s("DESC")),
            ("post_modified", s("DESC"))
        ]))
    );
    assert_eq!(get(&sorted, "order"), Some(s("DESC")));
    assert_eq!(get(&sorted, "posts_per_page"), Some(PhpValue::Int(3)));
}
