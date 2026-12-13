mod support;

use std::rc::Rc;

use speedyspec_router::dispatch::ChunkedAlternation;
use speedyspec_router::{TableCache, WpSubject};
use speedyspec_router_store_memory::MemoryRouteTableStore;
use speedyspec_routing::{GuardAnswer, Rule, RuleGuard};
use speedyspec_wp_rewrite::{
    LoopMatch, PregMatch, RawRule, RewriteOptions, RewriteState, RulesOutcome, WpOutcome,
    WpRouting, matched_query,
};
use support::fixture;

struct Accept;

/// The verbose page guard for a site with no pages: every `pagename` rule is rejected.
struct NoPages;

impl RuleGuard for NoPages {
    fn check(&self, rule: &Rule, _captures: &[Option<String>]) -> GuardAnswer {
        if rule.query.contains("pagename=") {
            GuardAnswer::Reject
        } else {
            GuardAnswer::Accept
        }
    }
}

impl RuleGuard for Accept {
    fn check(&self, _rule: &Rule, _captures: &[Option<String>]) -> GuardAnswer {
        GuardAnswer::Accept
    }
}

fn routing(f: &support::Fixture) -> WpRouting {
    let cache = Rc::new(TableCache::new(
        Rc::new(MemoryRouteTableStore::new()),
        Rc::new(ChunkedAlternation::default()),
    ));
    WpRouting::new(f.options.clone(), cache)
}

fn subject(path: &str) -> WpSubject {
    WpSubject {
        requested_path: path.into(),
        requested_file: path.into(),
    }
}

#[test]
fn routing_matches_postname() {
    let f = fixture("/%postname%/");
    let mut s = RewriteState::default();
    f.service.init(&mut s).unwrap();
    f.service
        .wp_rewrite_rules(&mut s, f.source.as_ref())
        .unwrap();
    let routing = routing(&f);
    match routing.resolve(&subject("hello-world"), &NoPages).unwrap() {
        WpOutcome::Matched(m) => {
            assert_eq!(m.matched_rule, "([^/]+)(?:/([0-9]+))?/?$");
            assert_eq!(m.matched_query, "name=hello-world&page=");
        }
        other => panic!("unexpected {other:?}"),
    }
    match routing.resolve(&subject("about"), &Accept).unwrap() {
        WpOutcome::Matched(m) => assert_eq!(m.matched_query, "pagename=about&page="),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn plain_permalinks_are_no_rewrite() {
    let f = fixture("");
    assert_eq!(
        routing(&f).resolve(&subject("anything"), &Accept).unwrap(),
        WpOutcome::NoRewrite
    );
}

#[test]
fn unmatched_path_is_no_match() {
    let f = fixture("/%postname%/");
    f.options
        .set_rules(&[Rule {
            pattern: "only$".into(),
            query: "index.php?only=1".into(),
        }])
        .unwrap();
    assert_eq!(
        routing(&f)
            .resolve(&subject("else/where"), &Accept)
            .unwrap(),
        WpOutcome::NoMatch
    );
}

#[test]
fn routing_rebuilds_after_option_change() {
    let f = fixture("/%postname%/");
    let routing = routing(&f);
    f.options
        .set_rules(&[Rule {
            pattern: "a$".into(),
            query: "index.php?a=1".into(),
        }])
        .unwrap();
    assert!(matches!(
        routing.resolve(&subject("a"), &Accept).unwrap(),
        WpOutcome::Matched(_)
    ));
    f.options
        .set_rules(&[Rule {
            pattern: "b$".into(),
            query: "index.php?b=1".into(),
        }])
        .unwrap();
    assert_eq!(
        routing.resolve(&subject("a"), &Accept).unwrap(),
        WpOutcome::NoMatch
    );
    assert!(matches!(
        routing.resolve(&subject("b"), &Accept).unwrap(),
        WpOutcome::Matched(_)
    ));
}

#[test]
fn resolve_rules_uses_the_rules_given() {
    let f = fixture("/%postname%/");
    let rules = vec![Rule {
        pattern: "given$".into(),
        query: "index.php?given=1".into(),
    }];
    match routing(&f)
        .resolve_rules(rules, &subject("given"), &Accept, f.pcre.as_ref())
        .unwrap()
    {
        RulesOutcome::Matched(m) => assert_eq!(m.matched_query, "given=1"),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        routing(&f)
            .resolve_rules(vec![], &subject("given"), &Accept, f.pcre.as_ref())
            .unwrap(),
        RulesOutcome::NoRewrite
    );
    assert!(f.pcre.calls().is_empty());
}

/// A guard that cannot answer, as the router-presentation middleware's is.
struct Unanswered;

impl RuleGuard for Unanswered {
    fn check(&self, _rule: &Rule, _captures: &[Option<String>]) -> GuardAnswer {
        GuardAnswer::Unavailable
    }
}

fn rule(pattern: &str, query: &str) -> Rule {
    Rule {
        pattern: pattern.into(),
        query: query.into(),
    }
}

fn captures(values: &[&str]) -> PregMatch {
    PregMatch::Matched(values.iter().map(|v| Some(v.as_bytes().to_vec())).collect())
}

fn loop_match(rule: &str, query: &str) -> RulesOutcome {
    RulesOutcome::MatchedQuery(LoopMatch {
        matched_rule: rule.as_bytes().to_vec(),
        matched_query: query.as_bytes().to_vec(),
    })
}

/// A branch reset compiles in no Rust engine: PCRE matches it, and the rules after it are never tried.
#[test]
fn needs_php_rule_matches_through_pcre() {
    let f = fixture("/%postname%/");
    f.pcre
        .answer(b"(?|(a)|(b))/?$", b"b", captures(&["b", "b"]));
    let rules = vec![
        rule("x$", "index.php?x=1"),
        rule("(?|(a)|(b))/?$", "index.php?p=$matches[1]"),
        rule(".*", "index.php?any=1"),
    ];
    assert_eq!(
        routing(&f)
            .resolve_rules(rules, &subject("b"), &Accept, f.pcre.as_ref())
            .unwrap(),
        loop_match("(?|(a)|(b))/?$", "p=b")
    );
    assert_eq!(f.pcre.calls(), vec![("(?|(a)|(b))/?$".into(), "b".into())]);
}

/// PCRE's no match (raw, then decoded) hands matching back to the router at the next rule.
#[test]
fn router_resumes_after_unmatched_pcre_rule() {
    let f = fixture("/%postname%/");
    let rules = vec![
        rule("(?|(a)|(b))/?$", "index.php?p=$matches[1]"),
        rule("([^/]+)/?$", "index.php?name=$matches[1]"),
    ];
    match routing(&f)
        .resolve_rules(rules, &subject("caf%C3%A9"), &Accept, f.pcre.as_ref())
        .unwrap()
    {
        RulesOutcome::Matched(m) => assert_eq!(m.matched_query, "name=caf%25C3%25A9"),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        f.pcre.calls(),
        vec![
            ("(?|(a)|(b))/?$".into(), "caf%C3%A9".into()),
            ("(?|(a)|(b))/?$".into(), "café".into()),
        ]
    );
}

/// The verbose page guard rejects a PCRE match: WordPress's `continue`, so the next rule matches.
#[test]
fn guard_rejecting_pcre_match_goes_on() {
    let f = fixture("/%postname%/");
    f.pcre.answer(
        b"(?|(.?.+?))/?$",
        b"missing",
        captures(&["missing", "missing"]),
    );
    let rules = vec![
        rule("(?|(.?.+?))/?$", "index.php?pagename=$matches[1]"),
        rule("([^/]+)/?$", "index.php?name=$matches[1]"),
    ];
    match routing(&f)
        .resolve_rules(rules, &subject("missing"), &NoPages, f.pcre.as_ref())
        .unwrap()
    {
        RulesOutcome::Matched(m) => assert_eq!(m.matched_query, "name=missing"),
        other => panic!("unexpected {other:?}"),
    }
}

/// Once a rule begins with the requested file, PCRE sees `file/path` for it and every later rule.
#[test]
fn pcre_rule_after_anchor_matches_file_and_path() {
    let f = fixture("/%postname%/");
    let rules = vec![
        rule("feed/(?|(rss))$", "index.php?feed=$matches[1]"),
        rule("archive/x$", "index.php?x=1"),
        rule("(?|(archive/.+))$", "index.php?a=$matches[1]"),
    ];
    f.pcre.answer(
        b"(?|(archive/.+))$",
        b"archive/2024",
        captures(&["archive/2024", "archive/2024"]),
    );
    let s = WpSubject {
        requested_path: "2024".into(),
        requested_file: "archive".into(),
    };
    assert_eq!(
        routing(&f)
            .resolve_rules(rules, &s, &Accept, f.pcre.as_ref())
            .unwrap(),
        loop_match("(?|(archive/.+))$", "a=archive%2F2024")
    );
    assert_eq!(f.pcre.calls()[0], ("feed/(?|(rss))$".into(), "2024".into()));
    assert_eq!(
        f.pcre.calls().last().unwrap(),
        &("(?|(archive/.+))$".into(), "archive/2024".into())
    );
}

#[test]
fn invalid_pcre_rule_is_skipped() {
    let f = fixture("/%postname%/");
    f.pcre.answer(b"(?|bad", b"bad", PregMatch::Failed);
    let rules = vec![
        rule("(?|bad", "index.php?bad=1"),
        rule("bad$", "index.php?ok=1"),
    ];
    match routing(&f)
        .resolve_rules(rules, &subject("bad"), &Accept, f.pcre.as_ref())
        .unwrap()
    {
        RulesOutcome::Matched(m) => assert_eq!(m.matched_query, "ok=1"),
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        f.pcre.calls().len(),
        2,
        "WordPress runs both preg_match() calls"
    );
}

#[test]
fn unanswered_guard_is_an_error() {
    let f = fixture("/%postname%/");
    let rules = vec![rule("([^/]+)/?$", "index.php?pagename=$matches[1]")];
    assert!(
        routing(&f)
            .resolve_rules(rules, &subject("about"), &Unanswered, f.pcre.as_ref())
            .is_err()
    );
}

fn raw(pattern: &[u8], query: &str) -> RawRule {
    RawRule {
        pattern: pattern.to_vec(),
        query: query.as_bytes().to_vec(),
    }
}

/// Rules PHP holds with a key that is not UTF-8 never reach the router: WordPress's loop runs from rule 0 over PCRE,
/// and the decoded path matches the Latin-1 rule.
#[test]
fn raw_rules_run_wordpress_loop_from_rule_zero() {
    let f = fixture("/%postname%/");
    let latin: &[u8] = b"caf\xE9/?$";
    let rules = vec![
        raw(latin, "index.php?latin=1"),
        raw(b"([^/]+)/?$", "index.php?name=$matches[1]"),
    ];
    f.pcre.answer(
        latin,
        b"caf\xE9",
        PregMatch::Matched(vec![Some(b"caf\xE9".to_vec())]),
    );
    assert_eq!(
        routing(&f)
            .resolve_raw_rules(&rules, &subject("caf%E9"), &Accept, f.pcre.as_ref())
            .unwrap(),
        RulesOutcome::MatchedQuery(LoopMatch {
            matched_rule: latin.to_vec(),
            matched_query: b"latin=1".to_vec(),
        })
    );
    let calls = f.pcre.calls.borrow().clone();
    assert_eq!(
        calls,
        vec![
            (latin.to_vec(), b"caf%E9".to_vec()),
            (latin.to_vec(), b"caf\xE9".to_vec()),
        ]
    );
}

/// PHP's `empty()`: `''` and `'0'` match only the rule `$`, with `$matches = array( '' )`.
#[test]
fn raw_rules_empty_path_matches_dollar() {
    let f = fixture("/%postname%/");
    let rules = vec![
        raw(b"(.*)", "index.php?all=1"),
        raw(b"$", "index.php?home=1&m=$matches[1]"),
    ];
    for path in ["", "0"] {
        assert_eq!(
            routing(&f)
                .resolve_raw_rules(&rules, &subject(path), &Accept, f.pcre.as_ref())
                .unwrap(),
            loop_match("$", "home=1&m=")
        );
    }
    assert!(f.pcre.calls().is_empty());
    let none = vec![raw(b"(.*)", "index.php?all=1")];
    assert_eq!(
        routing(&f)
            .resolve_raw_rules(&none, &subject(""), &Accept, f.pcre.as_ref())
            .unwrap(),
        RulesOutcome::NoMatch
    );
    assert_eq!(
        routing(&f)
            .resolve_raw_rules(&[], &subject("x"), &Accept, f.pcre.as_ref())
            .unwrap(),
        RulesOutcome::NoRewrite
    );
}

/// The anchor replay: from the first rule beginning with the requested file on, the subject is `file/path`; a file of
/// `'0'` is empty and anchors nothing.
#[test]
fn raw_rules_replay_requested_file_anchor() {
    let f = fixture("/%postname%/");
    let rules = vec![
        raw(b"a$", "index.php?a=1"),
        raw(b"archive/b$", "index.php?b=1"),
        raw(b"c$", "index.php?c=1"),
    ];
    let s = WpSubject {
        requested_path: "x".into(),
        requested_file: "archive".into(),
    };
    assert_eq!(
        routing(&f)
            .resolve_raw_rules(&rules, &s, &Accept, f.pcre.as_ref())
            .unwrap(),
        RulesOutcome::NoMatch
    );
    let subjects: Vec<String> = f.pcre.calls().into_iter().map(|(_, s)| s).collect();
    assert_eq!(
        subjects,
        vec!["x", "x", "archive/x", "archive/x", "archive/x", "archive/x"]
    );
    let zero = Rc::new(support::ScriptedPcre::default());
    let rules = vec![raw(b"0b$", "index.php?b=1")];
    let s = WpSubject {
        requested_path: "x".into(),
        requested_file: "0".into(),
    };
    routing(&f)
        .resolve_raw_rules(&rules, &s, &Accept, zero.as_ref())
        .unwrap();
    assert_eq!(zero.calls()[0].1, "x");
}

#[test]
fn matched_query_is_wordpress_substitution() {
    let caps =
        |v: &[&[u8]]| -> Vec<Option<Vec<u8>>> { v.iter().map(|c| Some(c.to_vec())).collect() };
    // Everything through the last `?` of the first line goes; a leading `?` stays.
    assert_eq!(
        matched_query(b"index.php?a=b?c=$matches[1]", &caps(&[b"x", b"y"])),
        b"c=y"
    );
    assert_eq!(
        matched_query(b"?a=$matches[1]", &caps(&[b"x", b"y"])),
        b"?a=y"
    );
    assert_eq!(matched_query(b"p=1\nq?r=2", &caps(&[b""])), b"p=1\nq?r=2");
    // Captures are URL-encoded byte for byte; a missing capture is empty; `$matches[0]` and `$matches[01]` stay.
    assert_eq!(
        matched_query(
            b"a=$matches[1]&b=$matches[3]&c=$matches[0]&d=$matches[01]",
            &caps(&[b"w", b"caf\xE9 /"])
        ),
        b"a=caf%E9+%2F&b=&c=$matches[0]&d=$matches[01]"
    );
    // addslashes() over the whole query.
    assert_eq!(
        matched_query(b"a='x\"\\\0", &caps(&[b""])),
        b"a=\\'x\\\"\\\\\\0"
    );
}

/// WordPress's default rules all take the router's fast path: PCRE is never asked, even when every rule is tried.
#[test]
fn default_rules_never_reach_pcre() {
    for structure in [
        "/%postname%/",
        "/%year%/%monthnum%/%day%/%postname%/",
        "/%year%/%monthnum%/%postname%/",
        "/archives/%post_id%",
        "/index.php/%postname%/",
        "/%category%/%postname%/",
    ] {
        let f = fixture(structure);
        let mut s = RewriteState::default();
        f.service.init(&mut s).unwrap();
        let rules = f
            .service
            .wp_rewrite_rules(&mut s, f.source.as_ref())
            .unwrap();
        assert!(!rules.is_empty(), "{structure}");
        let routing = routing(&f);
        for path in [
            "hello-world",
            "about/2",
            "2024/01/02/hello-world",
            "category/news/feed/rss2",
            "tag/x/page/3",
            "author/admin",
            "search/caf%C3%A9",
            "feed",
            "comments/feed",
            "hello-world/attachment/photo",
            "a/b/c/d/e/f/g/h/i",
            "caf%E9/%FF",
            "",
        ] {
            let outcome = routing
                .resolve_rules(rules.clone(), &subject(path), &NoPages, f.pcre.as_ref())
                .unwrap();
            assert!(
                !matches!(outcome, RulesOutcome::MatchedQuery(_)),
                "{structure} {path}: {outcome:?}"
            );
        }
        assert!(
            f.pcre.calls().is_empty(),
            "{structure}: {:?}",
            f.pcre.calls()
        );
    }
}

/// A look-behind and a `\K` rule are answered by PCRE (R10), not by fancy-regex.
#[test]
fn lookbehind_and_keep_out_rules_are_answered_by_pcre() {
    let f = fixture("/%postname%/");
    f.pcre
        .answer(b"a(?<=a)(b)/?$", b"ab", captures(&["ab", "b"]));
    f.pcre
        .answer(b"foo\\K(bar)/?$", b"foobar", captures(&["bar", "bar"]));
    let rules = vec![
        rule("a(?<=a)(b)/?$", "index.php?lb=$matches[1]"),
        rule("foo\\K(bar)/?$", "index.php?k=$matches[1]"),
        rule(".*", "index.php?any=1"),
    ];
    assert_eq!(
        routing(&f)
            .resolve_rules(rules.clone(), &subject("ab"), &Accept, f.pcre.as_ref())
            .unwrap(),
        loop_match("a(?<=a)(b)/?$", "lb=b")
    );
    assert_eq!(
        routing(&f)
            .resolve_rules(rules, &subject("foobar"), &Accept, f.pcre.as_ref())
            .unwrap(),
        loop_match("foo\\K(bar)/?$", "k=bar")
    );
}
