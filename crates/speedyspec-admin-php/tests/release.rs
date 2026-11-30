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
