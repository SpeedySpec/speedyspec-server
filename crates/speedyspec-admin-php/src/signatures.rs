//! WordPress's parameters for this crate's natives, as the pinned release (7.2-RC2) declares them: each name, and
//! for an optional parameter its default (the PHP constant expression WordPress writes), so PHP 8 named arguments
//! reach a native as they reach WordPress's function. `speedyspec-php-runtime`'s `native_signatures` test compares
//! every native with WordPress's declaration.

use speedyspec_hooks::Value;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError, Param};

/// A function's WordPress name (lowercase) and its parameters, in order: name, default when optional.
type Signature = (
    &'static str,
    &'static [(&'static str, Option<&'static str>)],
);

const SIGNATURES: &[Signature] = &[
    (
        "add_comments_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_dashboard_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_links_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_management_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_media_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_menu_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("icon_url", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_options_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_pages_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_plugins_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_posts_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_submenu_page",
        &[
            ("parent_slug", None),
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_theme_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    (
        "add_users_page",
        &[
            ("page_title", None),
            ("menu_title", None),
            ("capability", None),
            ("menu_slug", None),
            ("callback", Some("''")),
            ("position", Some("null")),
        ],
    ),
    ("get_admin_page_parent", &[("parent_page", Some("''"))]),
    (
        "get_plugin_page_hook",
        &[("plugin_page", None), ("parent_page", None)],
    ),
    (
        "get_plugin_page_hookname",
        &[("plugin_page", None), ("parent_page", None)],
    ),
    (
        "menu_page_url",
        &[("menu_slug", None), ("display", Some("true"))],
    ),
    ("remove_menu_page", &[("menu_slug", None)]),
    (
        "remove_submenu_page",
        &[("menu_slug", None), ("submenu_slug", None)],
    ),
];

/// WordPress's parameters for `name` (case-insensitive), as written; `None` when this crate declares no native
/// under that WordPress name.
pub(crate) fn signature(name: &str) -> Option<&'static [(&'static str, Option<&'static str>)]> {
    SIGNATURES
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, params)| *params)
}

/// WordPress's parameters for `name`, as the native builder declares them.
pub(crate) fn params(name: &str) -> Option<Vec<Param>> {
    signature(name).map(|params| {
        params
            .iter()
            .map(|(param, default)| match default {
                Some(default) => Param::optional(param, default),
                None => Param::required(param),
            })
            .collect()
    })
}

/// The native `name` running `handler`, declaring WordPress's parameters when WordPress declares the function, so
/// named arguments reach it; a name of SpeedySpec's own takes any arguments.
pub(crate) fn declare(
    name: &str,
    handler: impl Fn(&[Value]) -> Result<Value, NativeError> + 'static,
) -> FunctionBuilder<'static> {
    match params(name) {
        Some(params) => native::function_with_params(name, &params, handler),
        None => native::function(name, handler),
    }
}
