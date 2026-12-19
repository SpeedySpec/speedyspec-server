//! `url_to_postid()` and `wp_resolve_numeric_slug_conflicts()` against WordPress 7.2-RC2's own output
//! (tests/fixtures/url_to_postid, recorded by its record.php): the same collaborator calls, in the same order, with
//! the same arguments, and the same result.

mod support;

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use serde_json::{Value as Json, json};
use speedyspec_routing::{QueryValue, QueryVars, Rule};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_rewrite::memory::{MemoryPostLookup, RustUrlParsing};
use speedyspec_wp_rewrite::{
    Permalinks, PostLookup, PostQuery, PostRef, PostStatusFlags, PostTypes, PublicQueryVars,
    RandomablePostType, Rewrite, RewriteError, RewriteState,
};
use speedyspec_wp_rewrite::{RewriteApi, RewriteObject, RewriteStateSource, ServiceRewriteObject};
use support::{Fixture, fixture_customized};

/// The fixture's rewrite object: its service over its state source, read at each call.
fn object(f: &Fixture) -> ServiceRewriteObject {
    ServiceRewriteObject::new(f.service.clone(), f.source.clone())
}

fn cases() -> Json {
    serde_json::from_str(include_str!("fixtures/url_to_postid/cases.json")).unwrap()
}

/// A recorded value as query variables: `[ key, value ]` pairs, a nested array being pairs itself.
fn query_vars(pairs: &Json) -> QueryVars {
    pairs
        .as_array()
        .unwrap()
        .iter()
        .map(|pair| (scalar(&pair[0]), query_value(&pair[1])))
        .collect()
}

fn query_value(value: &Json) -> QueryValue {
    match value {
        Json::Array(_) => QueryValue::Map(query_vars(value)),
        other => QueryValue::Text(scalar(other)),
    }
}

/// PHP's string conversion of a recorded scalar.
fn scalar(value: &Json) -> String {
    match value {
        Json::String(s) => s.clone(),
        Json::Number(n) => n.to_string(),
        Json::Bool(true) => "1".into(),
        Json::Bool(false) | Json::Null => String::new(),
        other => panic!("not a scalar: {other}"),
    }
}

/// Query variables back as recorded pairs, every scalar as text (PHP's `page` integer compares as its digits).
fn pairs(vars: &QueryVars) -> Json {
    Json::Array(
        vars.iter()
            .map(|(key, value)| {
                let value = match value {
                    QueryValue::Text(text) => Json::String(text.clone()),
                    QueryValue::Map(entries) => pairs(entries),
                };
                json!([key, value])
            })
            .collect(),
    )
}

/// Every scalar as text, so a recorded `2` equals Rust's `"2"`.
fn textual(value: &Json) -> Json {
    match value {
        Json::Array(items) => Json::Array(items.iter().map(textual).collect()),
        Json::Object(map) => {
            Json::Object(map.iter().map(|(k, v)| (k.clone(), textual(v))).collect())
        }
        Json::Null => Json::Null,
        other => Json::String(scalar(other)),
    }
}

fn post_ref(value: &Json) -> Option<PostRef> {
    (!value.is_null()).then(|| PostRef {
        id: value["id"].as_u64().unwrap(),
        post_status: scalar(&value["status"]),
        post_type: scalar(&value["post_type"]),
        post_name: scalar(&value["name"]),
        post_date: scalar(&value["date"]),
        post_content: scalar(&value["content"]),
    })
}

/// WordPress's collaborators replayed from a recording: each call must be the next one recorded, with the same
/// arguments, and answers what WordPress's stub answered.
struct Script {
    calls: RefCell<VecDeque<Json>>,
    public_query_vars: Vec<String>,
    case: String,
}

impl Script {
    fn new(case: &Json) -> Script {
        Script {
            calls: RefCell::new(case["calls"].as_array().unwrap().iter().cloned().collect()),
            public_query_vars: case["public_query_vars"]
                .as_array()
                .map(|vars| {
                    vars.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            case: scalar(&case["name"]),
        }
    }

    fn next(&self, function: &str, args: Json) -> Json {
        let call = self.calls.borrow_mut().pop_front().unwrap_or_else(|| {
            panic!(
                "{}: {function}({args}) was not called by WordPress",
                self.case
            )
        });
        assert_eq!(
            (call[0].as_str().unwrap(), textual(&call[1])),
            (function, textual(&args)),
            "{}: the next call",
            self.case
        );
        call[2].clone()
    }

    fn remaining(&self) -> Vec<Json> {
        self.calls.borrow().iter().cloned().collect()
    }
}

impl PostLookup for Script {
    fn page_by_path(&self, path: &str, post_type: &str) -> Result<Option<PostRef>, RewriteError> {
        Ok(post_ref(
            &self.next("get_page_by_path", json!([path, post_type])),
        ))
    }

    fn verbose_page_status(&self, path: &str) -> Result<Option<String>, RewriteError> {
        Ok(
            post_ref(&self.next("get_page_by_path", json!([path, "page"])))
                .map(|page| page.post_status),
        )
    }

    fn post_status_object(&self, status: &str) -> Result<Option<PostStatusFlags>, RewriteError> {
        let flags = self.next("get_post_status_object", json!([status]));
        Ok((!flags.is_null()).then(|| PostStatusFlags {
            public: flags["public"].as_bool().unwrap(),
            protected: flags["protected"].as_bool().unwrap(),
            private: flags["private"].as_bool().unwrap(),
            exclude_from_search: flags["exclude_from_search"].as_bool().unwrap(),
        }))
    }

    fn post_exists(&self, id: u64) -> Result<bool, RewriteError> {
        Ok(self.next("get_post", json!([id])).as_bool().unwrap())
    }

    fn first_post_id(&self, query: &PostQuery) -> Result<u64, RewriteError> {
        let recorded_page_is_int = self.calls.borrow().front().and_then(|call| {
            call[1][0]
                .as_array()?
                .iter()
                .find(|pair| pair[0] == "page")
                .map(|pair| pair[1].is_number())
        });
        if let Some(is_int) = recorded_page_is_int {
            assert_eq!(
                query.page_is_int, is_int,
                "{}: page is an integer",
                self.case
            );
        }
        Ok(self
            .next("WP_Query", json!([pairs(&query.vars)]))
            .as_u64()
            .unwrap())
    }
}

impl Permalinks for Script {
    fn home_url(&self, path: &str) -> Result<String, RewriteError> {
        Ok(scalar(&self.next("home_url", json!([path]))))
    }

    fn set_url_scheme(&self, url: &str, scheme: Option<&str>) -> Result<String, RewriteError> {
        Ok(scalar(&self.next("set_url_scheme", json!([url, scheme]))))
    }
}

impl PostTypes for Script {
    fn custom_post_types(&self) -> Vec<(String, bool)> {
        Vec::new()
    }

    fn randomable_post_types(&self) -> Result<Vec<RandomablePostType>, RewriteError> {
        Ok(Vec::new())
    }

    fn query_vars(&self) -> Result<Vec<(String, String)>, RewriteError> {
        Ok(self
            .next("get_post_types", json!([]))
            .as_array()
            .unwrap()
            .iter()
            .map(|pair| (scalar(&pair[0]), scalar(&pair[1])))
            .collect())
    }
}

impl PublicQueryVars for Script {
    fn add_query_var(&self, _name: &str) -> Result<(), RewriteError> {
        Ok(())
    }

    fn public_query_vars(&self) -> Result<Vec<String>, RewriteError> {
        Ok(self.public_query_vars.clone())
    }
}

fn scripted(case: &Json, structure: &str, home: &str) -> (Fixture, Rc<Script>) {
    let script = Rc::new(Script::new(case));
    let s = script.clone();
    let f = fixture_customized(structure, home, home, move |deps| {
        deps.post_lookup = s.clone();
        deps.permalinks = s.clone();
        deps.post_types = s.clone();
        deps.query_vars = s.clone();
    });
    (f, script)
}

#[test]
fn url_to_postid_cases_match_wordpress() {
    let all = cases();
    let sets = all["rule_sets"].as_array().unwrap();
    let list = all["url_to_postid"].as_array().unwrap();
    assert!(list.len() >= 60, "{} cases", list.len());
    for case in list {
        let options = case["options"].as_object().unwrap();
        let structure = scalar(&options["permalink_structure"]);
        let (f, script) = scripted(case, &structure, &scalar(&case["home"]));
        for (name, value) in options {
            f.options.set(name, &scalar(value));
        }
        let rules: Vec<Rule> = sets[case["rule_set"].as_u64().unwrap() as usize]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| Rule {
                pattern: scalar(&r[0]),
                query: scalar(&r[1]),
            })
            .collect();
        speedyspec_wp_rewrite::RewriteOptions::set_rules(f.options.as_ref(), &rules).unwrap();
        let mut state = RewriteState::default();
        f.service.init(&mut state).unwrap();
        f.source.store(&state);
        let id = f
            .service
            .url_to_postid(&object(&f), &scalar(&case["url"]))
            .unwrap();
        assert_eq!(id, case["result"].as_u64().unwrap(), "{}", case["name"]);
        assert_eq!(
            script.remaining(),
            Vec::<Json>::new(),
            "{}: calls left",
            case["name"]
        );
    }
}

#[test]
fn numeric_slug_cases_match_wordpress() {
    let all = cases();
    let list = all["numeric_slugs"].as_array().unwrap();
    assert!(list.len() >= 20, "{} cases", list.len());
    for case in list {
        let (f, script) = scripted(case, &scalar(&case["structure"]), "http://example.org");
        let resolved = f
            .service
            .resolve_numeric_slug_conflicts(query_vars(&case["vars"]))
            .unwrap();
        assert_eq!(
            textual(&pairs(&resolved)),
            textual(&case["result"]),
            "{}",
            case["name"]
        );
        assert_eq!(
            script.remaining(),
            Vec::<Json>::new(),
            "{}: calls left",
            case["name"]
        );
    }
}

fn text_vars(pairs: &[(&str, &str)]) -> QueryVars {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), QueryValue::Text(v.to_string())))
        .collect()
}

#[test]
fn numeric_slug_untouched_without_date_vars() {
    let lookup = Rc::new(MemoryPostLookup::default());
    let vars = text_vars(&[("name", "2015"), ("page", "")]);
    let f = fixture_customized(
        "/%postname%/",
        "http://example.org",
        "http://example.org",
        {
            let lookup = lookup.clone();
            move |deps| deps.post_lookup = lookup.clone()
        },
    );
    let resolved = f
        .service
        .resolve_numeric_slug_conflicts(vars.clone())
        .unwrap();
    assert_eq!(resolved, vars);
    assert!(lookup.lookups.borrow().is_empty(), "no post is looked up");
}

/// A site at `http://example.org` with `/%postname%/` permalinks, the post `hello-world` (ID 1) answering the name
/// query.
fn postname_site() -> (Fixture, Rc<MemoryPostLookup>) {
    let lookup = Rc::new(MemoryPostLookup::default());
    lookup
        .answers
        .borrow_mut()
        .push((text_vars(&[("name", "hello-world"), ("page", "")]), 1));
    let f = fixture_customized(
        "/%postname%/",
        "http://example.org",
        "http://example.org",
        {
            let lookup = lookup.clone();
            move |deps| {
                deps.post_lookup = lookup.clone();
                deps.url_parsing = Rc::new(RustUrlParsing);
            }
        },
    );
    let mut state = RewriteState::default();
    f.service.init(&mut state).unwrap();
    f.service
        .flush_rules(&mut state, f.source.as_ref(), false)
        .unwrap();
    f.source.store(&state);
    (f, lookup)
}

#[test]
fn url_to_postid_filter_runs_first() {
    let (f, _lookup) = postname_site();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    f.hooks
        .add_filter(
            &HookName::from("url_to_postid"),
            Callback::rust("rewrite_to_hello", move |args: &[HookValue]| {
                log.borrow_mut().push(args[0].clone());
                Ok(HookValue::Str("http://example.org/hello-world/".into()))
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let id = f
        .service
        .url_to_postid(&object(&f), "http://elsewhere.test/nothing/")
        .unwrap();
    assert_eq!(
        id, 1,
        "the filtered URL is resolved, and the host check sees it"
    );
    assert_eq!(
        *seen.borrow(),
        vec![HookValue::Str("http://elsewhere.test/nothing/".into())]
    );
}

#[test]
fn foreign_host_is_zero() {
    let (f, lookup) = postname_site();
    let id = f
        .service
        .url_to_postid(&object(&f), "http://some-other-domain.com/hello-world/?p=7")
        .unwrap();
    assert_eq!(id, 0);
    assert!(
        lookup.queries.borrow().is_empty(),
        "no query runs for another host"
    );
}

#[test]
fn plain_permalink_p_param() {
    let lookup = Rc::new(MemoryPostLookup::default());
    let f = fixture_customized("", "http://example.org", "http://example.org", {
        let lookup = lookup.clone();
        move |deps| deps.post_lookup = lookup.clone()
    });
    let mut state = RewriteState::default();
    f.service.init(&mut state).unwrap();
    f.source.store(&state);
    assert_eq!(
        f.service
            .url_to_postid(&object(&f), "http://example.org/?p=5")
            .unwrap(),
        5
    );
    assert_eq!(
        f.service
            .url_to_postid(&object(&f), "http://example.org/hello-world/")
            .unwrap(),
        0,
        "plain permalinks have no rules to match"
    );
}

#[test]
fn rewrite_contract_reads_the_bound_state() {
    let (f, _lookup) = postname_site();
    let api = RewriteApi::new(f.service.clone(), Rc::new(object(&f)));
    assert_eq!(
        Rewrite::url_to_postid(&api, "http://example.org/hello-world/").unwrap(),
        1
    );
    assert!(Rewrite::using_permalinks(&api).unwrap());
    // Each call reads the object as it is now.
    let mut state = f.source.load().unwrap();
    state.permalink_structure = String::new();
    f.source.store(&state);
    assert!(!Rewrite::using_permalinks(&api).unwrap());
}

/// A rewrite object that fails every read: `url_to_postid()` must not touch `$wp_rewrite` before the rules.
struct NoRewriteObject;

impl RewriteObject for NoRewriteObject {
    fn using_permalinks(&self) -> Result<bool, RewriteError> {
        Err(RewriteError::new("using_permalinks() on null"))
    }
    fn wp_rewrite_rules(&self) -> Result<Vec<Rule>, RewriteError> {
        Err(RewriteError::new("wp_rewrite_rules() on null"))
    }
    fn using_index_permalinks(&self) -> Result<bool, RewriteError> {
        Err(RewriteError::new("using_index_permalinks() on null"))
    }
    fn index(&self) -> Result<String, RewriteError> {
        Err(RewriteError::new("index on null"))
    }
    fn use_verbose_page_rules(&self) -> Result<bool, RewriteError> {
        Err(RewriteError::new("use_verbose_page_rules on null"))
    }
}

#[test]
fn steps_before_the_rules_need_no_rewrite_object() {
    let (f, _lookup) = postname_site();
    let id = |url: &str| f.service.url_to_postid(&NoRewriteObject, url);
    assert_eq!(id("http://other.test/hello-world/").unwrap(), 0);
    assert_eq!(id("http://example.org/?p=5").unwrap(), 5);
    assert_eq!(
        id("http://example.org/hello-world/").unwrap_err().message,
        "wp_rewrite_rules() on null"
    );
}

#[test]
fn a_collaborator_error_propagates() {
    struct Failing;
    impl Permalinks for Failing {
        fn home_url(&self, _path: &str) -> Result<String, RewriteError> {
            Err(RewriteError::new("home_url filter threw"))
        }
        fn set_url_scheme(&self, url: &str, _scheme: Option<&str>) -> Result<String, RewriteError> {
            Ok(url.into())
        }
    }
    let f = fixture_customized(
        "/%postname%/",
        "http://example.org",
        "http://example.org",
        |deps| deps.permalinks = Rc::new(Failing),
    );
    let err = f
        .service
        .url_to_postid(&object(&f), "http://example.org/x/")
        .unwrap_err();
    assert_eq!(err.message, "home_url filter threw");
}
