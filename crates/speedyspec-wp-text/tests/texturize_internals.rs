//! The helpers `wptexturize()` uses, each against what WordPress 7.2-RC2's own functions return for the same input
//! (`fixtures/texturize-internals-7.2-RC2.json`, recorded by running RC2's `wptexturize_primes()`,
//! `_wptexturize_pushpop_element()`, `_get_wptexturize_split_regex()` and `_get_wptexturize_shortcode_regex()`, with
//! `wp_spaces_regexp()` at its default).

use serde_json::Value;
use speedyspec_wp_text::{
    DEFAULT_SPACES, pushpop_name, texturize_shortcode_regex_for, texturize_split_regex,
    wptexturize_primes_with,
};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/texturize-internals-7.2-RC2.json")).unwrap()
}

fn s(v: &Value) -> Vec<u8> {
    v.as_str().unwrap().as_bytes().to_vec()
}

fn strings(v: &Value) -> Vec<Vec<u8>> {
    v.as_array().unwrap().iter().map(s).collect()
}

#[test]
fn split_regex_matches_wordpress() {
    let f = fixture();
    assert_eq!(texturize_split_regex(b""), s(&f["split_empty"]));
    assert_eq!(texturize_split_regex(b"0"), s(&f["split_zero"]));
    assert_eq!(
        texturize_split_regex(&s(&f["shortcode"])),
        s(&f["split_sc"])
    );
    // WordPress caches the HTML part in a static; a later call without shortcodes gives the same string.
    assert_eq!(texturize_split_regex(b""), s(&f["split_empty_again"]));
}

#[test]
fn shortcode_regex_matches_wordpress() {
    let f = fixture();
    assert_eq!(
        texturize_shortcode_regex_for(&strings(&f["shortcode_names"])),
        s(&f["shortcode"])
    );
}

#[test]
fn primes_match_wordpress() {
    for case in fixture()["primes"].as_array().unwrap() {
        let a = strings(&case["args"]);
        let got =
            wptexturize_primes_with(&a[0], &a[1], &a[2], &a[3], &a[4], DEFAULT_SPACES).unwrap();
        assert_eq!(
            String::from_utf8_lossy(&got),
            case["result"].as_str().unwrap(),
            "{case}"
        );
    }
}

/// `_wptexturize_pushpop_element()` over a list stack, as `wptexturize()` keeps one.
fn pushpop(text: &[u8], stack: &mut Vec<Vec<u8>>, disabled: &[Vec<u8>]) {
    let Some((opening, tag)) = pushpop_name(text, stack.is_empty()) else {
        return;
    };
    if disabled.iter().any(|d| d == tag) {
        if opening {
            stack.push(tag.to_vec());
        } else if stack.last().is_some_and(|last| last == tag) {
            stack.pop();
        }
    }
}

#[test]
fn pushpop_matches_wordpress() {
    for case in fixture()["stacks"].as_array().unwrap() {
        let mut stack = strings(&case["stack"]);
        pushpop(&s(&case["text"]), &mut stack, &strings(&case["disabled"]));
        assert_eq!(stack, strings(&case["result"]), "{case}");
    }
}

/// An empty `$open_quote` is `explode()`'s empty separator: WordPress throws a `ValueError`; it must never loop.
#[test]
fn primes_with_an_empty_open_quote_is_an_error() {
    let out = speedyspec_wp_text::wptexturize_primes_with(
        b"it's",
        b"'",
        b"&#8242;",
        b"",
        b"&#8217;",
        b"[\\r\\n\\t ]",
    );
    assert!(matches!(
        out,
        Err(speedyspec_wp_text::PrimesError::EmptyOpenQuote)
    ));
}
