//! The area's PHP surface, for PHPStorm stubs: WordPress's signatures, untyped as WordPress declares them.

use speedyspec_php_stubs::{StubFunction, StubParam};

fn p(name: &str, ty: &str, default: Option<&str>) -> StubParam {
    StubParam {
        name: name.into(),
        ty: (!ty.is_empty()).then(|| ty.into()),
        default: default.map(Into::into),
        by_ref: false,
    }
}

fn f(name: &str, params: Vec<StubParam>, returns: &str, doc: &str) -> StubFunction {
    StubFunction {
        name: name.into(),
        params,
        returns: (!returns.is_empty()).then(|| returns.into()),
        doc: doc.into(),
    }
}

pub(crate) fn stubs() -> Vec<StubFunction> {
    vec![
        f(
            "add_settings_section",
            vec![
                p("id", "", None),
                p("title", "", None),
                p("callback", "", None),
                p("page", "", None),
                p("args", "", Some("array()")),
            ],
            "",
            "Adds a new section to a settings page.",
        ),
        f(
            "add_settings_field",
            vec![
                p("id", "", None),
                p("title", "", None),
                p("callback", "", None),
                p("page", "", None),
                p("section", "", Some("'default'")),
                p("args", "", Some("array()")),
            ],
            "",
            "Adds a new field to a section of a settings page.",
        ),
        f(
            "add_settings_error",
            vec![
                p("setting", "", None),
                p("code", "", None),
                p("message", "", None),
                p("type", "", Some("'error'")),
            ],
            "",
            "Registers a settings error to be displayed to the user.",
        ),
        f(
            "get_settings_errors",
            vec![
                p("setting", "", Some("''")),
                p("sanitize", "", Some("false")),
            ],
            "",
            "Fetches settings errors registered by add_settings_error().\n\n@return array[]",
        ),
        f(
            "settings_errors",
            vec![
                p("setting", "", Some("''")),
                p("sanitize", "", Some("false")),
                p("hide_on_update", "", Some("false")),
            ],
            "",
            "Displays settings errors registered by add_settings_error().",
        ),
        f(
            "wp_get_allowed_options",
            vec![],
            "",
            "Retrieves the options that each settings page may save through `wp-admin/options.php`.\n\n@return array[]",
        ),
        f(
            "option_update_filter",
            vec![p("options", "", None)],
            "",
            "Refreshes the value of the allowed options list available via the 'allowed_options' hook.\n\n@return array",
        ),
        f(
            "add_allowed_options",
            vec![p("new_options", "", None), p("options", "", Some("''"))],
            "",
            "Adds an array of options to the list of allowed options.\n\n@return array",
        ),
        f(
            "settings_fields",
            vec![p("option_group", "", None)],
            "",
            "Outputs nonce, action, and option_page fields for a settings page.",
        ),
        f(
            "do_settings_sections",
            vec![p("page", "", None)],
            "",
            "Prints out all settings sections added to a particular settings page.",
        ),
        f(
            "do_settings_fields",
            vec![p("page", "", None), p("section", "", None)],
            "",
            "Prints out the settings fields for a particular settings section.",
        ),
    ]
}
