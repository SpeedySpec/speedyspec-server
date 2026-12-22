//! The callbacks WordPress passes by name (`_make_url_clickable_cb()` and the rest): RC2's own match arrays, as its
//! formatting functions handed them over the corpus, through the domain cores.

mod common;

use common::text;
use speedyspec_wp_text::autop_newline_preservation;
use speedyspec_wp_text::email_clickable_cb;
use speedyspec_wp_text::helpers::iso_convert;
use speedyspec_wp_text::preg::MatchList;
use speedyspec_wp_text_corpus::{Php, PhpKey, assert_corpus};

#[path = "common/api.rs"]
mod api;

/// `$matches` as a callback indexes it: element `n` is group `n`.
fn matches(value: &Php) -> MatchList {
    let Php::Array(items) = value else {
        return MatchList::default();
    };
    let mut groups: Vec<Vec<u8>> = Vec::new();
    for (key, item) in items {
        let PhpKey::Int(n) = key else { continue };
        let n = usize::try_from(*n).expect("a group number");
        if n >= groups.len() {
            groups.resize(n + 1, Vec::new());
        }
        groups[n] = item.bytes().unwrap_or_default().to_vec();
    }
    MatchList(groups)
}

#[test]
fn callback_corpora_through_text_api() {
    let h = api::harness();
    let api = &h.api;
    assert_corpus("_autop_newline_preservation_helper", |args| {
        Php::Str(autop_newline_preservation(&matches(&args[0]).0[0]))
    });
    assert_corpus("_make_url_clickable_cb", |args| {
        Php::Str(api.url_clickable_cb(&matches(&args[0])).unwrap())
    });
    assert_corpus("_make_web_ftp_clickable_cb", |args| {
        Php::Str(api.web_ftp_clickable_cb(&matches(&args[0])).unwrap())
    });
    assert_corpus("_make_email_clickable_cb", |args| {
        Php::Str(email_clickable_cb(&matches(&args[0])))
    });
    assert_corpus("_make_clickable_rel_attr", |args| {
        Php::Str(api.clickable_rel_attr(text(&args[0])).unwrap())
    });
    assert_corpus("speedyspec_links_add_base_with", |args| {
        Php::Str(
            api.links_add_base_cb(&matches(&args[1]), text(&args[0]))
                .unwrap(),
        )
    });
    assert_corpus("speedyspec_links_add_target_with", |args| {
        Php::Str(
            api.links_add_target_cb(&matches(&args[1]), text(&args[0]))
                .unwrap(),
        )
    });
    assert_corpus("wp_pre_kses_less_than_callback", |args| {
        Php::Str(api.pre_kses_less_than_cb(&matches(&args[0]).0[0]).unwrap())
    });
    assert_corpus("_wp_iso_convert", |args| {
        Php::Str(vec![iso_convert(&matches(&args[0]).0[1])])
    });
}
