//! The text domain registry's rules, from RC2's `wpTextdomainRegistry.php`.

use speedyspec_wp_i18n::{I18nError, RegistryState, language_file_list};

const LANG: &str = "/wp/lang";

fn keys<V>(m: &indexmap::IndexMap<String, V>) -> Vec<&str> {
    m.keys().map(String::as_str).collect()
}

#[test]
fn set_appends_exactly_one_slash() {
    let mut r = RegistryState::default();
    r.set("d", "de_DE", Some("/a//"));
    assert_eq!(r.all["d"]["de_DE"].as_deref(), Some("/a/"));
    assert_eq!(r.current["d"].as_deref(), Some("/a/"));
    r.set("d", "fr_FR", Some("/foo/bar"));
    assert_eq!(r.current["d"].as_deref(), Some("/foo/bar/"));
    assert_eq!(keys(&r.all["d"]), ["de_DE", "fr_FR"]);
}

#[test]
fn set_empty_or_none_stores_false() {
    let mut r = RegistryState::default();
    r.set("a", "de_DE", None);
    r.set("b", "de_DE", Some(""));
    r.set("c", "de_DE", Some("0"));
    for d in ["a", "b", "c"] {
        assert_eq!(r.all[d]["de_DE"], None);
        assert_eq!(r.current[d], None);
    }
}

#[test]
fn has_is_true_for_an_unknown_domain() {
    assert!(RegistryState::default().has("unknown"));
}

#[test]
fn has_is_true_after_a_failed_lookup() {
    let mut r = RegistryState::default();
    r.set("d", "de_DE", None);
    assert!(r.has("d"), "current is false but set");
}

#[test]
fn has_is_false_when_only_other_state_exists() {
    let mut r = RegistryState::default();
    r.all
        .entry("d".into())
        .or_default()
        .insert("de_DE".into(), Some("/x/".into()));
    assert!(!r.has("d"));
}

#[test]
fn set_custom_path_after_a_failed_entry_makes_has_true_again() {
    let mut r = RegistryState::default();
    r.set("d", "de_DE", None);
    r.set_custom_path("d", "/p/languages//");
    assert_eq!(r.custom_paths["d"], "/p/languages");
    assert!(r.all["d"].is_empty());
    assert!(!r.current.contains_key("d"));
    assert!(r.has("d"));
}

#[test]
fn set_custom_path_keeps_found_entries_in_order() {
    let mut r = RegistryState::default();
    r.set("d", "de_DE", Some("/lang/plugins"));
    r.set("d", "fr_FR", None);
    r.set("d", "es_ES", Some("/lang/themes"));
    r.set("d", "it_IT", None);
    r.set_custom_path("d", "/c");
    assert_eq!(keys(&r.all["d"]), ["de_DE", "es_ES"]);
    assert!(!r.current.contains_key("d"), "current was false");
    // a successful current stays
    let mut r = RegistryState::default();
    r.set("d", "de_DE", Some("/x"));
    r.set_custom_path("d", "/c");
    assert_eq!(r.current["d"].as_deref(), Some("/x/"));
}

#[test]
fn set_custom_path_leaves_unknown_domain_all_alone() {
    let mut r = RegistryState::default();
    r.set_custom_path("d", "/c");
    assert!(!r.all.contains_key("d"));
}

#[test]
fn paths_for_domain_lists_plugins_themes_then_custom() {
    let mut r = RegistryState::default();
    assert_eq!(
        r.paths_for_domain("d", LANG),
        ["/wp/lang/plugins", "/wp/lang/themes"]
    );
    r.set_custom_path("d", "/c/");
    assert_eq!(
        r.paths_for_domain("d", LANG),
        ["/wp/lang/plugins", "/wp/lang/themes", "/c"]
    );
}

fn lister<'a>(
    files: &'a [(&'a str, &'a [&'a str])],
    calls: &'a mut Vec<String>,
) -> impl FnMut(&str) -> Result<Vec<String>, I18nError> + 'a {
    move |dir| {
        calls.push(dir.to_owned());
        Ok(files
            .iter()
            .find(|(d, _)| *d == dir)
            .map(|(_, f)| f.iter().map(|s| s.to_string()).collect())
            .unwrap_or_default())
    }
}

#[test]
fn resolve_finds_mo_and_stops_at_the_first_match() {
    let mut r = RegistryState::default();
    let mut calls = vec![];
    let files: [(&str, &[&str]); 2] = [
        ("/wp/lang/plugins", &["/wp/lang/plugins/foo-de_DE.mo"]),
        ("/wp/lang/themes", &["/wp/lang/themes/foo-de_DE.mo"]),
    ];
    let got = r
        .resolve("foo", "de_DE", LANG, lister(&files, &mut calls))
        .unwrap();
    assert_eq!(got.as_deref(), Some("/wp/lang/plugins/"));
    assert_eq!(calls, ["/wp/lang/plugins"]);
    assert_eq!(r.all["foo"]["de_DE"].as_deref(), Some("/wp/lang/plugins/"));
    assert_eq!(r.current["foo"].as_deref(), Some("/wp/lang/plugins/"));
}

#[test]
fn resolve_finds_l10n_php_in_a_later_location() {
    let mut r = RegistryState::default();
    r.set_custom_path("foo", "/c/lang/");
    let mut calls = vec![];
    let files: [(&str, &[&str]); 1] = [("/c/lang", &["/c/lang/foo-de_DE.l10n.php"])];
    let got = r
        .resolve("foo", "de_DE", LANG, lister(&files, &mut calls))
        .unwrap();
    assert_eq!(got.as_deref(), Some("/c/lang/"));
    assert_eq!(calls, ["/wp/lang/plugins", "/wp/lang/themes", "/c/lang"]);
}

#[test]
fn resolve_matches_the_whole_domain_not_a_prefix() {
    let mut r = RegistryState::default();
    let mut calls = vec![];
    let files: [(&str, &[&str]); 1] = [(
        "/wp/lang/plugins",
        &[
            "/wp/lang/plugins/foo-plugin-de_DE.mo",
            "/wp/lang/plugins/foo-plugin-2-de_DE.l10n.php",
        ],
    )];
    assert_eq!(
        r.resolve("foo", "de_DE", LANG, lister(&files, &mut calls))
            .unwrap(),
        None
    );
    assert_eq!(
        r.resolve("foo-plugin", "fr_FR", LANG, |_| Ok(files[0]
            .1
            .iter()
            .map(|s| s.to_string())
            .collect()))
            .unwrap(),
        None
    );
}

#[test]
fn resolve_falls_back_to_the_custom_path() {
    let mut r = RegistryState::default();
    r.set_custom_path("foo", "/c/lang//");
    let mut calls = vec![];
    let got = r
        .resolve("foo", "de_DE", LANG, lister(&[], &mut calls))
        .unwrap();
    assert_eq!(got.as_deref(), Some("/c/lang/"));
    assert_eq!(r.all["foo"]["de_DE"].as_deref(), Some("/c/lang/"));
    assert_eq!(r.current["foo"].as_deref(), Some("/c/lang/"));
}

#[test]
fn resolve_stores_false_when_nothing_is_found() {
    let mut r = RegistryState::default();
    let mut calls = vec![];
    let got = r
        .resolve("foo", "de_DE", LANG, lister(&[], &mut calls))
        .unwrap();
    assert_eq!(got, None);
    assert_eq!(r.all["foo"]["de_DE"], None);
    assert_eq!(r.current["foo"], None);
    assert!(r.has("foo"));
}

#[test]
fn resolve_propagates_a_listing_error_without_touching_state() {
    let mut r = RegistryState::default();
    let err = r.resolve("foo", "de_DE", LANG, |_| {
        Err(I18nError::Type("boom".into()))
    });
    assert!(matches!(err, Err(I18nError::Type(_))));
    assert_eq!(r, RegistryState::default());
}

#[test]
fn language_file_list_puts_mo_files_before_php_files() {
    assert_eq!(
        language_file_list(
            vec!["a.mo".into(), "b.mo".into()],
            vec!["c.l10n.php".into()]
        ),
        ["a.mo", "b.mo", "c.l10n.php"]
    );
}
