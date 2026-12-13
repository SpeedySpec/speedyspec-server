mod support;

use speedyspec_wp_rewrite::{IndexPermalinks, RewriteState};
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
    assert_eq!(f.service.using_index_permalinks(&s), IndexPermalinks::Yes);
    assert!(!f.service.using_mod_rewrite_permalinks(&s));
}

#[test]
fn index_permalinks_reject_other_prefix() {
    let f = fixture("");
    let s = state("/blog/%postname%/", "index.php");
    assert_eq!(f.service.using_index_permalinks(&s), IndexPermalinks::No);
    assert!(f.service.using_mod_rewrite_permalinks(&s));
}

#[test]
fn invalid_index_pattern_is_reported() {
    let f = fixture("");
    let s = state("/index.php/%postname%/", "a(b");
    assert_eq!(
        f.service.using_index_permalinks(&s),
        IndexPermalinks::InvalidPattern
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
