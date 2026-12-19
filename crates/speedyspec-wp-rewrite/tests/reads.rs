mod support;

use speedyspec_wp_rewrite::{IndexPermalinks, PregMatch, RewriteState};
use support::fixture;

fn state(structure: &str, index: &str) -> RewriteState {
    RewriteState {
        permalink_structure: structure.into(),
        index: index.into(),
        ..RewriteState::default()
    }
}

#[test]
fn using_permalinks_is_false_for_empty_structure() {
    let f = fixture("");
    assert!(!f.service.using_permalinks(&state("", "index.php")));
    assert!(
        f.service
            .using_permalinks(&state("/%postname%/", "index.php"))
    );
}

#[test]
fn index_permalinks_match_unescaped_index() {
    let f = fixture("");
    let s = state("/indexXphp/%postname%/", "index.php");
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::Yes
    );
    assert!(!f.service.using_mod_rewrite_permalinks(&s).unwrap());
}

#[test]
fn index_permalinks_reject_other_prefix() {
    let f = fixture("");
    let s = state("/blog/%postname%/", "index.php");
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::No
    );
    assert!(f.service.using_mod_rewrite_permalinks(&s).unwrap());
}

#[test]
fn invalid_index_pattern_is_reported() {
    let f = fixture("");
    let s = state("/index.php/%postname%/", "a(b");
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::InvalidPattern
    );
    assert_eq!(
        f.pcre.calls(),
        vec![("/*a(b".to_string(), "/index.php/%postname%/".to_string())]
    );
}

#[test]
fn preg_index_uses_matches_when_set() {
    let f = fixture("");
    let mut s = state("", "index.php");
    assert_eq!(f.service.preg_index(&s, "3"), "$3");
    s.matches = "matches".into();
    assert_eq!(f.service.preg_index(&s, "3"), "$matches[3]");
}

#[test]
fn plain_index_is_answered_without_pcre() {
    let f = fixture("");
    let s = state("/index.php/%postname%/", "index.php");
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::Yes
    );
    assert!(f.pcre.calls().is_empty());
}

/// `'#^/*' . 'in#dex' . '#'` ends at the index's `#`: PCRE decides what the rest means.
#[test]
fn index_with_hash_goes_to_pcre() {
    let f = fixture("");
    let s = state("/in#dex/%postname%/", "in#dex");
    f.pcre
        .answer(b"/*in#dex", b"/in#dex/%postname%/", PregMatch::Failed);
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::InvalidPattern
    );
    assert!(f.service.using_mod_rewrite_permalinks(&s).unwrap());
    assert_eq!(f.pcre.calls().len(), 2);
}

/// A lookbehind is valid PCRE that the `regex` crate rejects: PCRE's match counts.
#[test]
fn pcre_only_index_that_matches_is_index_permalinks() {
    let f = fixture("");
    let s = state("/index.php/%postname%/", "(?<=/)index.php");
    f.pcre.answer(
        b"/*(?<=/)index.php",
        b"/index.php/%postname%/",
        PregMatch::Matched(vec![Some(b"/index.php".to_vec())]),
    );
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::Yes
    );
    assert!(!f.service.using_mod_rewrite_permalinks(&s).unwrap());
}

/// PHP's `empty()` holds `"0"` empty.
#[test]
fn zero_structure_is_no_permalinks() {
    let f = fixture("");
    let s = state("0", "");
    assert!(!f.service.using_permalinks(&s));
    assert_eq!(
        f.service.using_index_permalinks(&s).unwrap(),
        IndexPermalinks::No
    );
    assert!(!f.service.using_mod_rewrite_permalinks(&s).unwrap());
    assert!(f.pcre.calls().is_empty());
}

#[test]
fn zero_matches_is_empty_in_preg_index() {
    let f = fixture("");
    let mut s = state("", "index.php");
    s.matches = "0".into();
    assert_eq!(f.service.preg_index(&s, "3"), "$3");
}
