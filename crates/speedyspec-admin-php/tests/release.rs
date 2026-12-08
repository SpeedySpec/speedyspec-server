//! The prepared release's plugin.php keeps everything but the ported functions and their docblocks.

use speedyspec_admin_php::{PORTED_FUNCTIONS, strip_ported};

fn source() -> String {
    let mut out = String::from(
        "<?php\n/**\n * Kept.\n */\nfunction get_plugin_data( $plugin_file ) {\n\treturn array();\n}\n\n",
    );
    for name in PORTED_FUNCTIONS {
        out.push_str(&format!("/**\n * Docs for {name}.\n *\n * @since 1.5.0\n */\nfunction {name}( $a ) {{\n\tif ( $a ) {{\n\t\treturn 1;\n\t}}\n}}\n\n"));
    }
    out.push_str("function get_admin_page_title() {\n\treturn '';\n}\n");
    out
}

#[test]
fn prepared_release_has_no_ported_functions() {
    let stripped = strip_ported(&source()).unwrap();
    for name in PORTED_FUNCTIONS {
        assert!(
            !stripped.contains(&format!("function {name}(")),
            "{name} kept"
        );
        assert!(
            !stripped.contains(&format!("Docs for {name}.")),
            "{name}'s docblock kept"
        );
    }
    assert!(stripped.contains("function get_plugin_data("));
    assert!(stripped.contains(" * Kept."));
    assert!(stripped.contains("function get_admin_page_title("));
}

#[test]
fn a_missing_function_is_an_error() {
    let err = strip_ported("<?php\nfunction get_plugin_data() {\n}\n").unwrap_err();
    assert!(err.contains("add_menu_page"), "{err}");
}

fn declared(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|l| l.strip_prefix("function "))
        .map(|l| l.split('(').next().unwrap().trim().to_string())
        .collect()
}

/// The pinned release's `template.php` and `plugin.php` lose exactly the settings functions the settings area
/// declares, and keep everything else.
#[test]
fn settings_functions_stripped_from_the_pinned_release() {
    use speedyspec_admin_php::{SETTINGS_FUNCTIONS, strip_settings};
    let release = speedyspec_compat::wordpress_release(&speedyspec_compat::pinned_wordpress())
        .expect("the pinned release");
    for (file, names) in SETTINGS_FUNCTIONS {
        let path = release.join("wp-admin/includes").join(file);
        let source = std::fs::read_to_string(&path).unwrap();
        let before = declared(&source);
        let stripped = strip_settings(&source, names);
        let after = declared(&stripped);
        for name in *names {
            assert!(
                !after.iter().any(|n| n == name),
                "{file} still declares {name}"
            );
        }
        let kept: Vec<&String> = before
            .iter()
            .filter(|n| !names.contains(&n.as_str()))
            .collect();
        assert_eq!(
            after.iter().collect::<Vec<_>>(),
            kept,
            "{file} keeps the rest"
        );
    }
}

#[test]
fn settings_strip_leaves_a_file_without_them_unchanged() {
    let source = "<?php\nfunction get_plugin_data() {\n}\n";
    assert_eq!(
        speedyspec_admin_php::strip_settings(source, &["settings_fields"]),
        source
    );
}
