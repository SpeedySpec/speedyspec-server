//! `WP_Query`'s loop, postdata and conditionals against WordPress 7.2-RC2 and PHP 8.5.

mod support;

#[test]
fn conformance() {
    speedyspec_wp_query_contracts::conformance::query_loop_suite(&support::cursor::neutral_loop);
}

use std::path::PathBuf;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_query::php_builtins::call;
use speedyspec_wp_query_contracts::conformance::LoopWorld;
use speedyspec_wp_query_contracts::{PostObjects, QueryError, QueryState};
use support::parse::arg;
use support::site::SiteStrings;
use support::{list, s};

/// A checked-in fixture's cases, PHP 8.5's.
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

/// A plain object of `class` with `properties` in order.
fn object(class: &str, properties: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Object {
        class: class.into(),
        properties: properties
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    }
}

/// The page strval.json's answers are about: ID 5, `About Us`, `about`.
fn about() -> PhpValue {
    object(
        "WP_Post",
        vec![
            ("ID", PhpValue::Int(5)),
            ("post_title", s("About Us")),
            ("post_name", s("about")),
            ("post_type", s("page")),
        ],
    )
}

/// `get_page_by_path()` finding the page for every path.
struct EveryPath;

impl PostObjects for EveryPath {
    fn page_by_path(&self, _path: &PhpValue, _post_type: &[u8]) -> Result<PhpValue, QueryError> {
        Ok(about())
    }
    fn get_post(&self, _post: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Null)
    }
    fn post_type_object(&self, _post_type: &PhpValue) -> Result<PhpValue, QueryError> {
        Ok(PhpValue::Null)
    }
}

/// `is_page( $x )` on a page query for [`about`], over `under`.
fn is_page_of(
    under: &speedyspec_wp_query_contracts::conformance::LoopUnderTest,
    x: &PhpValue,
) -> Result<bool, QueryError> {
    let mut state = QueryState {
        queried_object: Some(about()),
        ..QueryState::default()
    };
    state.flags.is_page = Some(PhpValue::Bool(true));
    under.conditionals.is_page(&mut state, x)
}

#[test]
fn strval_in_array_matches_php_cli() {
    let cases = fixture("strval");
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let world = LoopWorld::default();
    let plain = support::cursor::neutral_loop_with(
        &world,
        Rc::new(support::cursor::WorldPosts { pages: Vec::new() }),
        Rc::new(SiteStrings),
    );
    let paths =
        support::cursor::neutral_loop_with(&world, Rc::new(EveryPath), Rc::new(SiteStrings));
    let (mut errors, mut matched) = (0, 0);
    for case in &cases {
        let x = arg(&case["x"]);
        let mapped = call(&SiteStrings, "strval_map", std::slice::from_ref(&x));
        let identity = is_page_of(&plain, &x);
        let with_paths = is_page_of(&paths, &x);
        match case.get("error") {
            Some(error) => {
                errors += 1;
                let message = case["message"].as_str().unwrap();
                assert_eq!(error.as_str(), Some("Error"), "{case}");
                for (what, outcome) in [
                    ("strval_map", mapped.map(|_| true)),
                    ("is_page", identity),
                    ("is_page with paths", with_paths),
                ] {
                    assert!(
                        matches!(&outcome, Err(QueryError::Thrown { class, message: m }) if class == "Error" && m == message),
                        "{case}: {what} {outcome:?}"
                    );
                }
            }
            None => {
                let mapped = mapped.unwrap_or_else(|e| panic!("{case}: {e}"));
                assert_eq!(mapped, arg(&case["mapped"]), "{case}: mapped");
                // The strict in_array() of each of the three, as the conditionals make it.
                let PhpValue::Array(_) = &mapped else {
                    panic!("{case}: strval_map answers an array");
                };
                let strict = |needle: PhpValue| {
                    call(&SiteStrings, "in_array_strict", &[needle, mapped.clone()]).unwrap()
                        == PhpValue::Bool(true)
                };
                let expected = case["in_array"].as_bool().unwrap();
                assert_eq!(
                    strict(s("5")) || strict(s("About Us")) || strict(s("about")),
                    expected,
                    "{case}: in_array"
                );
                matched += usize::from(expected);
                assert_eq!(
                    identity.unwrap(),
                    case["is_page"].as_bool().unwrap(),
                    "{case}: is_page"
                );
                assert_eq!(
                    with_paths.unwrap(),
                    case["with_paths"].as_bool().unwrap(),
                    "{case}: is_page with paths"
                );
            }
        }
    }
    // The fixture reaches every branch: the throw, a match and a miss.
    assert!(errors > 0 && matched > 0 && matched + errors < cases.len());
}

#[test]
fn nextpage_split_matches_php_cli() {
    let cases = fixture("nextpage");
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let under = support::cursor::neutral_loop(&LoopWorld::default());
    let mut multipage = 0;
    for case in &cases {
        let content = case["content"].as_str().unwrap();
        let post = object(
            "WP_Post",
            vec![
                ("ID", PhpValue::Int(9)),
                ("post_author", s("1")),
                ("post_date", s("2026-11-30 10:20:30")),
                ("post_content", s(content)),
            ],
        );
        let data = under
            .query_loop
            .generate_postdata(&mut QueryState::default(), &HookValue::Null, &post)
            .unwrap()
            .expect("a post");
        let pages: Vec<PhpValue> = case["pages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| s(p.as_str().unwrap()))
            .collect();
        let count = pages.len() as i64;
        assert_eq!(data.pages, list(pages), "{content:?}");
        assert_eq!(data.numpages, count, "{content:?}");
        assert_eq!(data.multipage, i64::from(count > 1), "{content:?}");
        multipage += usize::from(count > 1);
    }
    assert!(multipage > 0 && multipage < cases.len());
}

// ---- the compat/query-loop replay ----

use support::loop_replay::{CallCheck, Group, replay_loop_corpus};

/// The replayed calls of `group`: each must match, and exactly `replayed` of them run (so a call that starts being
/// skipped fails the test); the skips are tallied by reason and printed.
fn assert_group(group: Group, replayed: usize) -> (usize, usize) {
    let checks: Vec<CallCheck> = replay_loop_corpus()
        .into_iter()
        .filter(|c| c.group == group)
        .collect();
    let mut skips: std::collections::BTreeMap<&str, usize> = Default::default();
    let mut failed = Vec::new();
    let mut ran = 0;
    let mut statements = 0;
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
        "{group:?}: {} calls, {ran} replayed, {} skipped, {statements} port statements passed over",
        checks.len(),
        checks.len() - ran
    );
    for (reason, n) in &skips {
        eprintln!("  skipped {n}: {reason}");
    }
    assert!(
        failed.is_empty(),
        "{} of {ran} calls differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert_eq!(ran, replayed, "the {group:?} calls replayed");
    (ran, checks.len() - ran)
}

#[test]
fn loop_matches_recording() {
    assert_group(Group::Loop, 223);
}

#[test]
fn postdata_matches_recording() {
    assert_group(Group::Postdata, 75);
}

#[test]
fn conditionals_match_recording() {
    assert_group(Group::Conditionals, 179);
}

#[test]
fn comment_loop_matches_recording() {
    assert_group(Group::Comments, 21);
}

// ---- the global `get_queried_object_id()` generate_postdata() reads ----

/// `generate_postdata()`'s `$more` reads the *global* `get_queried_object_id()` (query.php L104, through
/// `$GLOBALS['wp_query']`), never `$this`'s: with `$this` a single post's query for post 9, `$more` is 1 only where
/// `$wp_query` is that query. A fresh `$wp_query` answers 0; an unset or non-object one is PHP's `Error` after the
/// function's `global $wp_query;` creates it, null.
#[test]
fn postdata_reads_the_global_query() {
    let world = LoopWorld::default();
    let under = support::cursor::neutral_loop(&world);
    let post = object(
        "WP_Post",
        vec![
            ("ID", PhpValue::Int(9)),
            ("post_author", s("1")),
            ("post_date", s("2026-11-30 10:20:30")),
            ("post_content", s("A")),
        ],
    );
    let single = || {
        let mut state = QueryState {
            post: Some(post.clone()),
            ..QueryState::default()
        };
        state.flags.is_single = Some(PhpValue::Bool(true));
        state.flags.is_singular = Some(PhpValue::Bool(true));
        state
    };
    let owner = HookValue::Str("this".into());
    let more = |state: &mut QueryState| {
        format!(
            "{:?}",
            under
                .query_loop
                .generate_postdata(state, &owner, &post)
                .map(|d| d.expect("a post").more)
        )
    };
    // `$wp_query` a fresh main query (the factory's): its queried object id is 0, so not the post's.
    assert_eq!(more(&mut single()), "Ok(0)");
    // `$wp_query` this very query: its own queried object, post 9.
    under.globals.write_global("wp_query", s("this")).unwrap();
    let mut state = single();
    assert_eq!(more(&mut state), "Ok(1)");
    assert_eq!(state.queried_object_id, Some(PhpValue::Int(9)));
    // No `$wp_query`: `global $wp_query;` creates it, null, and the call on null throws.
    under.globals.unset_global("wp_query").unwrap();
    let error = |on: &str| {
        format!(
            "{:?}",
            Err::<i64, _>(QueryError::Thrown {
                class: "Error".into(),
                message: format!("Call to a member function get_queried_object_id() on {on}"),
            })
        )
    };
    assert_eq!(more(&mut single()), error("null"));
    assert_eq!(
        under.globals.read_global("wp_query").unwrap(),
        Some(PhpValue::Null)
    );
    under
        .globals
        .write_global("wp_query", PhpValue::Int(3))
        .unwrap();
    assert_eq!(more(&mut single()), error("int"));
}

// ---- a subclass's get_queried_object_id(), reached through the global (fix round 1) ----

use speedyspec_wp_query::{NativeQuery, QueryThis, VarsRef};

/// `$this` as a subclass overriding only `get_queried_object_id()` is: that answers `answer`; every other step is
/// WordPress's, in Rust, with this `$this` running the bodies, so the override is seen wherever RC2 dispatches.
struct OverridesQueriedId<'a> {
    inner: NativeQuery<'a>,
    api: &'a speedyspec_wp_query::QueryLoopApi,
    answer: PhpValue,
    calls: std::cell::Cell<usize>,
    /// The error the next read-back of a lent state gives (an object that cannot be read back), once.
    read_back: std::cell::RefCell<Option<QueryError>>,
}

impl QueryThis for OverridesQueriedId<'_> {
    fn owner(&self) -> HookValue {
        self.inner.owner()
    }
    fn before_hook(&self, state: &QueryState, given: Option<&PhpValue>) -> Result<(), QueryError> {
        self.inner.before_hook(state, given)
    }
    fn after_hook(
        &self,
        state: &mut QueryState,
        given: Option<&mut PhpValue>,
    ) -> Result<(), QueryError> {
        self.inner.after_hook(state, given)
    }
    fn init(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.inner.init(state)
    }
    fn reclaim_state(&self, state: &mut QueryState) -> Result<(), QueryError> {
        self.inner.reclaim_state(state)?;
        self.read_back.borrow_mut().take().map_or(Ok(()), Err)
    }
    fn fill_query_vars(
        &self,
        state: &mut QueryState,
        query_vars: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        self.inner.fill_query_vars(state, query_vars)
    }
    fn parse_tax_query(&self, state: &mut QueryState, vars: VarsRef<'_>) -> Result<(), QueryError> {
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
    fn setup_postdata(&self, state: &mut QueryState, post: &PhpValue) -> Result<bool, QueryError> {
        self.api.setup_postdata_with(self, state, post)
    }
    fn generate_postdata(
        &self,
        state: &mut QueryState,
        post: &PhpValue,
    ) -> Result<PhpValue, QueryError> {
        Ok(self
            .api
            .generate_postdata_with(self, state, post)?
            .map_or(PhpValue::Bool(false), |d| d.compact()))
    }
    fn is_page(&self, state: &mut QueryState, page: Option<&PhpValue>) -> Result<bool, QueryError> {
        self.api.is_page_with(self, state, page.unwrap_or(&s("")))
    }
    fn is_single(
        &self,
        state: &mut QueryState,
        post: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        self.api.is_single_with(self, state, post.unwrap_or(&s("")))
    }
    fn is_feed(
        &self,
        state: &mut QueryState,
        feeds: Option<&PhpValue>,
    ) -> Result<bool, QueryError> {
        self.api.is_feed_with(self, state, feeds.unwrap_or(&s("")))
    }
    fn global_queried_object_id(&self, query: &PhpValue) -> Result<PhpValue, QueryError> {
        self.inner.global_queried_object_id(query)
    }
    fn get_queried_object_id(&self, _state: &mut QueryState) -> Result<PhpValue, QueryError> {
        self.calls.set(self.calls.get() + 1);
        Ok(self.answer.clone())
    }
}

/// RC2's global `get_queried_object_id()` (query.php L59-L62) runs `$wp_query->get_queried_object_id()`: where the
/// global is a subclass overriding it, `generate_postdata()`'s `$more` follows the override's id, not the queried
/// post's. Here the query is single post 1, and the override answers 2: post 2 is on its permalink (`$more` 1,
/// `the_post` sees it in `$GLOBALS['more']`), post 1 is not. Where the global is another query the override is not
/// reached.
#[test]
fn subclass_queried_id_reaches_postdata() {
    let under = support::cursor::neutral_loop(&LoopWorld::default());
    let api = support::cursor::LAST_API
        .with(|last| last.borrow().clone())
        .unwrap();
    let post = |id: i64| {
        object(
            "WP_Post",
            vec![
                ("ID", PhpValue::Int(id)),
                ("post_author", s("1")),
                ("post_date", s("2026-11-30 10:20:30")),
                ("post_content", s("A")),
            ],
        )
    };
    let single = || {
        let mut state = QueryState {
            post: Some(post(1)),
            ..QueryState::default()
        };
        state.flags.is_single = Some(PhpValue::Bool(true));
        state.flags.is_singular = Some(PhpValue::Bool(true));
        state
    };
    let this = OverridesQueriedId {
        inner: api.native(HookValue::Str("sub".into())),
        api: &api,
        answer: PhpValue::Int(2),
        calls: std::cell::Cell::new(0),
        read_back: std::cell::RefCell::new(None),
    };
    under.globals.write_global("wp_query", s("sub")).unwrap();
    let more = |id: i64| {
        api.generate_postdata_with(&this, &mut single(), &post(id))
            .unwrap()
            .expect("a post")
            .more
    };
    assert_eq!((more(2), more(1)), (1, 0));
    assert_eq!(this.calls.get(), 2, "the override ran for each");
    assert!(
        api.setup_postdata_with(&this, &mut single(), &post(2))
            .unwrap()
    );
    assert_eq!(
        under.globals.read_global("more").unwrap(),
        Some(PhpValue::Int(1))
    );
    // The stock body, through a `$this` without the override: post 1 is the queried one.
    let native = api.native(HookValue::Str("sub".into()));
    let stock = api
        .generate_postdata_with(&native, &mut single(), &post(1))
        .unwrap()
        .unwrap();
    assert_eq!(stock.more, 1);
    // `$wp_query` another (fresh) query: its own id, 0, and the override is not asked.
    under
        .globals
        .write_global("wp_query", object("WP_Query", vec![]))
        .unwrap();
    assert_eq!((more(2), more(1)), (0, 0));
    assert_eq!(this.calls.get(), 3, "only setup_postdata's call since");
    // A plain object that is no query: the method PHP cannot find.
    under
        .globals
        .write_global("wp_query", object("stdClass", vec![]))
        .unwrap();
    let error = format!(
        "{:?}",
        api.generate_postdata_with(&this, &mut single(), &post(1))
            .map(|_| ())
    );
    assert!(
        error.contains("Call to undefined method stdClass::get_queried_object_id()"),
        "{error}"
    );
}

/// A decision-4 boundary whose object cannot be read back after the port call (fix round 1 of task 7): the step
/// that crossed fails with the read's error, though the port call itself answered, and nothing after it runs.
#[test]
fn a_failed_read_back_fails_the_crossing() {
    let under = support::cursor::neutral_loop(&LoopWorld::default());
    let api = support::cursor::LAST_API
        .with(|last| last.borrow().clone())
        .unwrap();
    let post = object(
        "WP_Post",
        vec![
            ("ID", PhpValue::Int(1)),
            ("post_author", s("1")),
            ("post_date", s("2026-11-30 10:20:30")),
            ("post_content", s("A")),
        ],
    );
    let unread = || QueryError::Thrown {
        class: "RuntimeException".into(),
        message: "the object could not be read back".into(),
    };
    let this = OverridesQueriedId {
        inner: api.native(HookValue::Str("sub".into())),
        api: &api,
        answer: PhpValue::Int(1),
        calls: std::cell::Cell::new(0),
        read_back: std::cell::RefCell::new(Some(unread())),
    };
    under.globals.write_global("wp_query", s("sub")).unwrap();
    // generate_postdata()'s first crossing is get_userdata(): its read-back fails, so the override is never asked.
    let made = api.generate_postdata_with(&this, &mut QueryState::default(), &post);
    assert_eq!(format!("{made:?}"), format!("{:?}", Err::<(), _>(unread())));
    assert_eq!(
        this.calls.get(),
        0,
        "nothing ran after the failed read-back"
    );
    // The next crossing reads back: the same call answers.
    assert!(
        api.generate_postdata_with(&this, &mut QueryState::default(), &post)
            .unwrap()
            .is_some()
    );
}

/// `is_tax()` intersects its argument with the registered taxonomies: a queried term of an unregistered taxonomy
/// is no taxonomy archive of it, whatever the argument says.
#[test]
fn is_tax_needs_a_registered_taxonomy() {
    let term = object(
        "WP_Term",
        vec![
            ("term_id", PhpValue::Int(3)),
            ("name", s("Red")),
            ("slug", s("red")),
            ("taxonomy", s("color")),
        ],
    );
    let taxed = || {
        let mut state = QueryState {
            queried_object: Some(term.clone()),
            ..QueryState::default()
        };
        state.flags.is_tax = Some(PhpValue::Bool(true));
        state
    };
    for (registered, taxonomy, expected) in [
        (vec![], s("color"), false),
        (vec![s("shape")], s("color"), false),
        (vec![s("color")], s("color"), true),
        (vec![s("color")], list(vec![s("shape"), s("color")]), true),
        (vec![s("shape")], list(vec![s("shape"), s("color")]), false),
    ] {
        let mut world = LoopWorld::default();
        world.taxonomies = registered.clone();
        let under = support::cursor::neutral_loop(&world);
        assert_eq!(
            under
                .conditionals
                .is_tax(&mut taxed(), &taxonomy, &s("red"))
                .unwrap(),
            expected,
            "registered {registered:?}, is_tax( {taxonomy:?}, 'red' )"
        );
    }
}
