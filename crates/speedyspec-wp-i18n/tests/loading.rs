//! The text domain loading functions' rules, from RC2's `l10n.php`.

use speedyspec_wp_i18n::loading::{
    available_language, installed_translation, jit_mofile, pomo_header_value,
    translation_candidates,
};

#[test]
fn candidates_put_the_php_file_first() {
    assert_eq!(
        translation_candidates("x.mo", "php"),
        ["x.l10n.php", "x.mo"]
    );
    assert_eq!(
        translation_candidates("/l/de_DE.mo", "php"),
        ["/l/de_DE.l10n.php", "/l/de_DE.mo"]
    );
}

#[test]
fn candidates_for_mo_are_the_mo_file_alone() {
    assert_eq!(translation_candidates("x.mo", "mo"), ["x.mo"]);
}

#[test]
fn candidates_for_an_unknown_format_are_php() {
    assert_eq!(
        translation_candidates("x.mo", "json"),
        ["x.l10n.php", "x.mo"]
    );
}

#[test]
fn candidates_replace_the_last_three_bytes_as_substr_replace_does() {
    // substr_replace( $mofile, '.l10n.php', -3 ): whatever the name ends with.
    assert_eq!(
        translation_candidates("x.txt", "php"),
        ["x..l10n.php", "x.txt"]
    );
    assert_eq!(translation_candidates("ab", "php"), [".l10n.php", "ab"]);
}

#[test]
fn jit_mofile_under_a_theme_directory_is_the_locale() {
    let (t, s) = ("/themes/parent/", "/themes/child/");
    assert_eq!(
        jit_mofile("/themes/parent/languages/", "d", "de_DE", t, s),
        "/themes/parent/languages/de_DE.mo"
    );
    assert_eq!(
        jit_mofile("/themes/child/lang/", "d", "de_DE", t, s),
        "/themes/child/lang/de_DE.mo"
    );
}

#[test]
fn jit_mofile_elsewhere_is_domain_dash_locale() {
    assert_eq!(
        jit_mofile(
            "/wp/lang/plugins/",
            "acme",
            "de_DE",
            "/themes/parent/",
            "/themes/parent/"
        ),
        "/wp/lang/plugins/acme-de_DE.mo"
    );
}

#[test]
fn available_language_strips_both_extensions() {
    assert_eq!(available_language("/l/de_DE.mo").as_deref(), Some("de_DE"));
    assert_eq!(
        available_language("/l/fr_FR.l10n.php").as_deref(),
        Some("fr_FR")
    );
}

#[test]
fn available_language_drops_cities_ms_and_admin_files() {
    for file in [
        "/l/continents-cities-de_DE.mo",
        "/l/ms-de_DE.mo",
        "/l/admin-de_DE.l10n.php",
        "/l/admin-network-de_DE.mo",
    ] {
        assert_eq!(available_language(file), None, "{file}");
    }
}

#[test]
fn available_language_keeps_a_name_that_is_only_the_suffix() {
    // basename( '.mo', '.mo' ) is '.mo': PHP never strips the whole name.
    assert_eq!(available_language("/l/.mo").as_deref(), Some(".mo"));
}

#[test]
fn installed_translation_reads_domain_and_locale() {
    assert_eq!(
        installed_translation("admin-de_DE.mo"),
        Some(("admin".into(), "de_DE".into()))
    );
    assert_eq!(
        installed_translation("de_DE.mo"),
        Some(("default".into(), "de_DE".into()))
    );
    assert_eq!(
        installed_translation("/l/plugins/my-plugin-pt_BR_formal.l10n.php"),
        Some(("my-plugin".into(), "pt_BR_formal".into()))
    );
    assert_eq!(
        installed_translation("/l/themes/twenty-ca.mo"),
        Some(("twenty".into(), "ca".into()))
    );
}

#[test]
fn installed_translation_skips_other_files() {
    assert_eq!(installed_translation("readme.txt"), None);
    assert_eq!(installed_translation("DE.mo"), None);
    assert_eq!(installed_translation("foo-de_DEx.mo"), None);
    assert_eq!(installed_translation("q-de_D.mo"), None);
}

#[test]
fn installed_translation_backtracks_as_pcre() {
    // Checked against PHP's preg_match().
    assert_eq!(
        installed_translation("a-b-de_DE_x1.mo"),
        Some(("a-b".into(), "de_DE_x1".into()))
    );
    assert_eq!(
        installed_translation("xx_YY_z9-abc.l10n.php"),
        Some(("xx_YY_z9".into(), "abc".into()))
    );
}

#[test]
fn installed_translation_is_unanchored_as_preg_match() {
    // The match need not reach the end of the name.
    assert_eq!(
        installed_translation("x-de.mo.bak"),
        Some(("x".into(), "de".into()))
    );
}

#[test]
fn pomo_header_value_drops_the_closing_quote_and_newline() {
    assert_eq!(pomo_header_value("x\\n\""), "x");
    assert_eq!(pomo_header_value("x\""), "x");
    assert_eq!(pomo_header_value("x"), "x");
    assert_eq!(pomo_header_value("x\\n"), "x\\n");
}
