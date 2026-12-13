use std::cell::RefCell;

use speedyspec_http::Method;
use speedyspec_router::dispatch::{ChunkedAlternation, RegexSetStrategy};
use speedyspec_router::{CompiledTable, RouteRequest, Router, RuleSlot, WpSubject};
use speedyspec_routing::{
    DispatchStrategy, GuardAnswer, QueryValue, Resolution, RouteMatch, Rule, RuleGuard,
};

type Answer = Box<dyn Fn(&Rule, &[Option<String>]) -> GuardAnswer>;

struct Guard {
    answer: Answer,
    seen: RefCell<Vec<String>>,
}

impl Guard {
    fn accept() -> Guard {
        Guard::new(|_, _| GuardAnswer::Accept)
    }

    fn new(answer: impl Fn(&Rule, &[Option<String>]) -> GuardAnswer + 'static) -> Guard {
        Guard {
            answer: Box::new(answer),
            seen: RefCell::new(Vec::new()),
        }
    }
}

impl RuleGuard for Guard {
    fn check(&self, rule: &Rule, captures: &[Option<String>]) -> GuardAnswer {
        self.seen.borrow_mut().push(rule.pattern.clone());
        (self.answer)(rule, captures)
    }
}

fn rules(pairs: &[(&str, &str)]) -> Vec<Rule> {
    pairs
        .iter()
        .map(|(p, q)| Rule {
            pattern: p.to_string(),
            query: q.to_string(),
        })
        .collect()
}

fn strategies() -> Vec<Box<dyn DispatchStrategy>> {
    vec![
        Box::new(ChunkedAlternation::default()),
        Box::new(RegexSetStrategy::default()),
    ]
}

fn resolve_with(
    strategy: &dyn DispatchStrategy,
    rule_list: Vec<Rule>,
    path: &str,
    file: &str,
    guard: &dyn RuleGuard,
) -> Resolution {
    let mut router: Router<&str> = Router::new();
    router.rules(RuleSlot::AfterRoutes, rule_list);
    let table = CompiledTable::compile(&router.data().unwrap(), strategy).unwrap();
    let request = RouteRequest {
        method: Method::Get,
        path: format!("/{path}"),
        wordpress: Some(WpSubject {
            requested_path: path.into(),
            requested_file: file.into(),
        }),
    };
    table.resolve(&request, guard, &[], false)
}

fn matched(resolution: &Resolution) -> Option<(&str, &str)> {
    match resolution {
        Resolution::Route(RouteMatch::Rule(m)) => {
            Some((m.matched_rule.as_str(), m.matched_query.as_str()))
        }
        _ => None,
    }
}

#[test]
fn empty_path_matches_only_dollar() {
    for s in strategies() {
        let list = rules(&[
            ("(.*)", "index.php?all=$matches[1]"),
            ("$", "index.php?home=1"),
        ]);
        let r = resolve_with(s.as_ref(), list, "", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("$", "home=1")));
        let r = resolve_with(
            s.as_ref(),
            rules(&[("(.*)", "index.php?all=1")]),
            "",
            "",
            &Guard::accept(),
        );
        assert_eq!(r, Resolution::NotFound { allowed: vec![] });
    }
}

#[test]
fn rule_match_has_query_vars() {
    for s in strategies() {
        let list = rules(&[(
            "([^/]+)(?:/([0-9]+))?/?$",
            "index.php?name=$matches[1]&page=$matches[2]",
        )]);
        match resolve_with(s.as_ref(), list, "hello-world", "", &Guard::accept()) {
            Resolution::Route(RouteMatch::Rule(m)) => {
                assert_eq!(m.matched_rule, "([^/]+)(?:/([0-9]+))?/?$");
                assert_eq!(m.matched_query, "name=hello-world&page=");
                assert_eq!(
                    m.query_vars,
                    vec![
                        ("name".to_string(), QueryValue::Text("hello-world".into())),
                        ("page".to_string(), QueryValue::Text("".into())),
                    ]
                );
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[test]
fn encoded_path_tries_raw_then_decoded_per_rule() {
    for s in strategies() {
        let list = rules(&[
            ("caf%C3%A9/?$", "index.php?a=1"),
            ("café/?$", "index.php?b=1"),
        ]);
        let r = resolve_with(s.as_ref(), list, "caf%C3%A9", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("caf%C3%A9/?$", "a=1")));
        let list = rules(&[
            ("café/?$", "index.php?b=1"),
            ("caf%C3%A9/?$", "index.php?a=1"),
        ]);
        let r = resolve_with(s.as_ref(), list, "caf%C3%A9", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("café/?$", "b=1")));
    }
}

#[test]
fn anchor_rule_prepends_requested_file() {
    for s in strategies() {
        let list = rules(&[
            ("nomatch$", "index.php?x=1"),
            (
                "index.php/([0-9]{4})/([0-9]{2})/?$",
                "index.php?year=$matches[1]&monthnum=$matches[2]",
            ),
        ]);
        let r = resolve_with(s.as_ref(), list, "2024/01", "index.php", &Guard::accept());
        assert_eq!(matched(&r).map(|m| m.1), Some("year=2024&monthnum=01"));
    }
}

#[test]
fn anchor_switch_persists_for_later_rules() {
    for s in strategies() {
        let list = rules(&[
            ("index.php/zzz$", "index.php?x=1"),
            ("index.php/(.+)$", "index.php?rest=$matches[1]"),
        ]);
        let r = resolve_with(s.as_ref(), list, "2024/01", "index.php", &Guard::accept());
        assert_eq!(matched(&r).map(|m| m.1), Some("rest=2024%2F01"));
    }
}

#[test]
fn rejected_guard_resumes_next_rule() {
    for s in strategies() {
        let list = rules(&[
            ("(.+?)/?$", "index.php?pagename=$matches[1]"),
            ("(.+?)/?$", "index.php?name=$matches[1]"),
        ]);
        let guard = Guard::new(|rule, _| {
            if rule.query.contains("pagename") {
                GuardAnswer::Reject
            } else {
                GuardAnswer::Accept
            }
        });
        let r = resolve_with(s.as_ref(), list, "missing-page", "", &guard);
        assert_eq!(matched(&r).map(|m| m.1), Some("name=missing-page"));
        assert_eq!(guard.seen.borrow().len(), 2);
    }
}

#[test]
fn unavailable_guard_is_pending() {
    for s in strategies() {
        let list = rules(&[
            ("x$", "index.php?x=1"),
            ("(.+?)/?$", "index.php?pagename=$matches[1]"),
        ]);
        let guard = Guard::new(|_, _| GuardAnswer::Unavailable);
        let r = resolve_with(s.as_ref(), list, "about", "", &guard);
        assert_eq!(
            r,
            Resolution::Route(RouteMatch::PendingGuard { rule_index: 1 })
        );
    }
}

#[test]
fn resume_from_pending_continues() {
    for s in strategies() {
        let list = rules(&[
            ("(.+?)/?$", "index.php?pagename=$matches[1]"),
            ("(.+?)/?$", "index.php?name=$matches[1]"),
        ]);
        let mut router: Router<&str> = Router::new();
        router.rules(RuleSlot::AfterRoutes, list);
        let table = CompiledTable::compile(&router.data().unwrap(), s.as_ref()).unwrap();
        let subject = WpSubject {
            requested_path: "about".into(),
            requested_file: "".into(),
        };
        match table.resume(&subject, 1, &Guard::accept()) {
            Some(RouteMatch::Rule(m)) => assert_eq!(m.matched_query, "name=about"),
            other => panic!("unexpected {other:?}"),
        }
        assert_eq!(table.resume(&subject, 2, &Guard::accept()), None);
    }
}

#[test]
fn needs_php_stops_in_order() {
    for s in strategies() {
        let list = rules(&[
            ("x$", "index.php?x=1"),
            ("(?|(a)|(b))/?$", "index.php?p=$matches[1]"),
            ("b$", "index.php?b=1"),
        ]);
        let r = resolve_with(s.as_ref(), list.clone(), "b", "", &Guard::accept());
        assert_eq!(r, Resolution::Route(RouteMatch::NeedsPhp { rule_index: 1 }));
        let r = resolve_with(s.as_ref(), list, "x", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("x$", "x=1")));
    }
}

#[test]
fn rules_skipped_without_wordpress_subject() {
    let mut router: Router<&str> = Router::new();
    router.rules(RuleSlot::AfterRoutes, rules(&[("(.*)", "index.php?all=1")]));
    let table =
        CompiledTable::compile(&router.data().unwrap(), &ChunkedAlternation::default()).unwrap();
    let request = RouteRequest {
        method: Method::Get,
        path: "/anything".into(),
        wordpress: None,
    };
    assert_eq!(
        table.resolve(&request, &Guard::accept(), &[], false),
        Resolution::NotFound { allowed: vec![] }
    );
}

#[test]
fn routes_win_over_after_rules_and_before_rules_win_over_routes() {
    let mut router: Router<&str> = Router::new();
    router.get("/sitemap.xml", "sitemap");
    router.rules(
        RuleSlot::AfterRoutes,
        rules(&[("sitemap\\.xml", "index.php?sitemap=index")]),
    );
    let table =
        CompiledTable::compile(&router.data().unwrap(), &ChunkedAlternation::default()).unwrap();
    let request = RouteRequest {
        method: Method::Get,
        path: "/sitemap.xml".into(),
        wordpress: Some(WpSubject {
            requested_path: "sitemap.xml".into(),
            requested_file: "sitemap.xml".into(),
        }),
    };
    assert!(matches!(
        table.resolve(&request, &Guard::accept(), &[], false),
        Resolution::Route(RouteMatch::Route { .. })
    ));
    router.rules(
        RuleSlot::BeforeRoutes,
        rules(&[("sitemap\\.xml", "index.php?before=1")]),
    );
    let table =
        CompiledTable::compile(&router.data().unwrap(), &ChunkedAlternation::default()).unwrap();
    assert_eq!(
        matched(&table.resolve(&request, &Guard::accept(), &[], false)).map(|m| m.1),
        Some("before=1")
    );
}

/// WordPress runs `preg_match( "#^$match#", ... )` without `/u`: shorthand classes are ASCII and `.` is one byte.
#[test]
fn rules_match_with_pcre_byte_semantics() {
    for s in strategies() {
        let words = rules(&[("product/(\\w+)/?$", "index.php?product=$matches[1]")]);
        let r = resolve_with(s.as_ref(), words, "product/caf%C3%A9", "", &Guard::accept());
        assert_eq!(
            r,
            Resolution::NotFound { allowed: vec![] },
            "\\w must not match é"
        );
        let bytes = rules(&[("x/(.{2})$", "index.php?two=$matches[1]")]);
        let r = resolve_with(s.as_ref(), bytes, "x/%C3%A9", "", &Guard::accept());
        assert_eq!(
            matched(&r).map(|m| m.1),
            Some("two=%C3%A9"),
            ". counts bytes"
        );
        let insensitive = rules(&[("(?i)CAFÉ$", "index.php?c=1")]);
        let r = resolve_with(s.as_ref(), insensitive, "caf%C3%A9", "", &Guard::accept());
        assert_eq!(
            r,
            Resolution::NotFound { allowed: vec![] },
            "(?i) folds ASCII only"
        );
    }
}

/// PHP's `empty("0")` is true, so `parse_request` treats the path `0` as empty and tries only `$`.
#[test]
fn zero_path_is_empty_like_php() {
    for s in strategies() {
        let list = rules(&[
            ("(.*)", "index.php?all=$matches[1]"),
            ("$", "index.php?home=1"),
        ]);
        let r = resolve_with(s.as_ref(), list, "0", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("$", "home=1")));
    }
}

/// PCRE's `$` also matches before a final newline (here a decoded `%0A`). Expected values are PHP's `preg_match`.
#[test]
fn dollar_matches_before_a_final_newline() {
    let cases = [
        ("hello/?$", "index.php?h=1", "h=1"),
        ("([a-z]+)/?$", "index.php?name=$matches[1]", "name=hello"),
    ];
    for s in strategies() {
        for (pattern, query, expected) in cases {
            let r = resolve_with(
                s.as_ref(),
                rules(&[(pattern, query)]),
                "hello%0A",
                "",
                &Guard::accept(),
            );
            assert_eq!(matched(&r), Some((pattern, expected)), "{pattern}");
        }
        // A `$` inside a capturing group or before more pattern needs a look-ahead, which only fancy-regex runs:
        // PCRE answers it (R10).
        for pattern in ["(hello$)", "hello$\\n"] {
            let r = resolve_with(
                s.as_ref(),
                rules(&[(pattern, "index.php?x=1")]),
                "hello%0A",
                "",
                &Guard::accept(),
            );
            assert_eq!(
                r,
                Resolution::Route(RouteMatch::NeedsPhp { rule_index: 0 }),
                "{pattern}"
            );
        }
    }
}

/// `parse_request` matches `"#^$match#"`: an unescaped `#` ends the pattern, `preg_match` fails, and the rule never
/// matches; `\#` is a literal `#`.
#[test]
fn unescaped_hash_rule_never_matches() {
    for s in strategies() {
        let list = rules(&[("a#b", "index.php?x=1"), ("a\\#b", "index.php?y=1")]);
        let r = resolve_with(s.as_ref(), list, "a%23b", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("a\\#b", "y=1")));
    }
}

/// `^zzz|b` leaves `b` unanchored, so it matches `xb` anywhere; the earlier rule still wins over `^x`.
#[test]
fn top_level_alternation_keeps_rule_order() {
    for s in strategies() {
        let list = rules(&[("zzz|b", "index.php?first=1"), ("x", "index.php?second=1")]);
        let r = resolve_with(s.as_ref(), list, "xb", "", &Guard::accept());
        assert_eq!(matched(&r), Some(("zzz|b", "first=1")));
    }
}

/// The `regex` crate reads `a++` as `(a+)+`, and fancy-regex runs Unicode semantics over a lossily decoded subject:
/// a possessive rule is PCRE's to answer (R10), so matching stops there for PHP.
#[test]
fn possessive_quantifiers_need_pcre() {
    for strategy in strategies() {
        let rule_list = rules(&[
            ("x$", "index.php?x=1"),
            ("a++a/?$", "index.php?possessive=1"),
            ("(a)++/?$", "index.php?group=$matches[1]"),
        ]);
        let r = resolve_with(strategy.as_ref(), rule_list, "aaa", "aaa", &Guard::accept());
        assert_eq!(r, Resolution::Route(RouteMatch::NeedsPhp { rule_index: 1 }));
        // `(\w++)/?$` against the decoded `café`: fancy-regex would match; it is never asked.
        let rule_list = rules(&[("(\\w++)/?$", "index.php?w=$matches[1]")]);
        let r = resolve_with(
            strategy.as_ref(),
            rule_list,
            "caf%C3%A9",
            "caf%C3%A9",
            &Guard::accept(),
        );
        assert_eq!(r, Resolution::Route(RouteMatch::NeedsPhp { rule_index: 0 }));
    }
}

/// Look-behind and `\K` compile in fancy-regex, but only PCRE has PHP's byte semantics: matching stops for PHP at the
/// first such rule, even when a later rule would match in Rust (R10).
#[test]
fn lookbehind_and_keep_out_need_pcre() {
    for strategy in strategies() {
        for pattern in ["a(?<=a)b/?$", "foo\\Kbar/?$", "a(?=b)b/?$"] {
            let rule_list = rules(&[(pattern, "index.php?p=1"), (".*", "index.php?any=1")]);
            let r = resolve_with(strategy.as_ref(), rule_list, "zzz", "zzz", &Guard::accept());
            assert_eq!(
                r,
                Resolution::Route(RouteMatch::NeedsPhp { rule_index: 0 }),
                "{pattern}"
            );
        }
        // A rule before it that matches in Rust still wins.
        let rule_list = rules(&[("zzz$", "index.php?z=1"), ("a(?<=a)b/?$", "index.php?p=1")]);
        let r = resolve_with(strategy.as_ref(), rule_list, "zzz", "zzz", &Guard::accept());
        assert_eq!(matched(&r), Some(("zzz$", "z=1")));
    }
}

/// `! empty( $requested_file )`: a requested file of `'0'` anchors nothing.
#[test]
fn zero_requested_file_anchors_nothing() {
    for strategy in strategies() {
        let rule_list = rules(&[
            ("0/x$", "index.php?anchored=1"),
            ("x$", "index.php?plain=1"),
        ]);
        let r = resolve_with(strategy.as_ref(), rule_list, "x", "0", &Guard::accept());
        assert_eq!(matched(&r), Some(("x$", "plain=1")));
    }
}

fn plain_with(
    strategy: &dyn DispatchStrategy,
    rule_list: Vec<Rule>,
    subject: &str,
    guard: &dyn RuleGuard,
) -> Option<RouteMatch> {
    let mut router: Router<&str> = Router::new();
    router.rules(RuleSlot::AfterRoutes, rule_list);
    let table = CompiledTable::compile(&router.data().unwrap(), strategy).unwrap();
    table.resolve_plain(subject, 0, guard)
}

fn plain_rule(found: &Option<RouteMatch>) -> Option<&str> {
    match found {
        Some(RouteMatch::Rule(m)) => Some(m.matched_rule.as_str()),
        _ => None,
    }
}

/// `url_to_postid()`'s loop: one `preg_match()` per rule against the path as given. An empty path is tried against
/// every rule in order, an encoded path is not retried decoded, and a rule naming a requested file anchors nothing.
#[test]
fn plain_matching_is_url_to_postid_loop() {
    for s in strategies() {
        let list = rules(&[
            ("(.*)", "index.php?all=$matches[1]"),
            ("$", "index.php?home=1"),
        ]);
        assert_eq!(
            plain_rule(&plain_with(s.as_ref(), list, "", &Guard::accept())),
            Some("(.*)")
        );
        let list = rules(&[
            ("café/?$", "index.php?b=1"),
            ("caf%C3%A9/?$", "index.php?a=1"),
        ]);
        assert_eq!(
            plain_rule(&plain_with(s.as_ref(), list, "caf%C3%A9", &Guard::accept())),
            Some("caf%C3%A9/?$")
        );
        let list = rules(&[("café/?$", "index.php?b=1")]);
        assert_eq!(
            plain_with(s.as_ref(), list, "caf%C3%A9", &Guard::accept()),
            None
        );
        let reject_first = Guard::new(|rule, _| {
            if rule.pattern == "(.+)$" {
                GuardAnswer::Reject
            } else {
                GuardAnswer::Accept
            }
        });
        let list = rules(&[
            ("(.+)$", "index.php?pagename=$matches[1]"),
            ("([^/]+)$", "index.php?name=$matches[1]"),
        ]);
        assert_eq!(
            plain_rule(&plain_with(s.as_ref(), list, "x", &reject_first)),
            Some("([^/]+)$")
        );
        let list = rules(&[("a(?<=a)b/?$", "index.php?p=1"), (".*", "index.php?any=1")]);
        assert_eq!(
            plain_with(s.as_ref(), list, "zzz", &Guard::accept()),
            Some(RouteMatch::NeedsPhp { rule_index: 0 })
        );
    }
}
