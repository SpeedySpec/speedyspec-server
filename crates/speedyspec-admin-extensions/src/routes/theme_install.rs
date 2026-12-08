//! Add Themes' routes (`WP_REST_Admin_Theme_Install_Controller`, `EP/class-wp-rest-admin-theme-install-controller.php`):
//!
//! - `GET themes/directory` (operation `ss-admin-api/themes-directory`): a page of the theme directory as theme.js
//!   asks for it (`get_directory()`, `wp_admin_query_theme_directory()` and `_wp_admin_theme_directory_api()`,
//!   `AD/theme-install-page.php:388,443`): only the parameters given, 100 per page, the fields only
//!   `{"reviews_url": true}` (R10), the stored WordPress.org username for the Favorites browse without one, then
//!   `install_themes_table_api_args_{browse}`; each theme of the answer as its card ([`theme_card`]).
//! - `POST themes/install` (operation `ss-admin-api/themes-install`): Install (`install_package()`,
//!   `wp_admin_install_theme()` and `_wp_admin_install_theme()`, `AD/package-actions.php:763,888`): the package is
//!   only `themes_api()`'s download link for the slug, run by [`PackageWrite`] with the request's credentials, the
//!   skin's `api` the theme's WordPress.org data; the answer `{slug, themeName, activate, customize, blockTheme}`
//!   with the screen's part (`theme-install` by default).
//! - `POST themes/favorites-user` (plain): the Favorites form's username (`save_favorites_user()`,
//!   `wp_admin_save_wporg_username()`), stored as the current user's `wporg_favorites` meta.
//!
//! The checks come in this order: the arguments, as the REST server checks them; the signed-in user and
//! `install_themes` (`theme_install_forbidden`); the screen's builder (install); then the slug and the areas, each
//! before anything is asked or installed (directory: `extension-directory`, then `themes`, which only the cards
//! read; install: `extension-directory`, `upgrader`, `themes`).

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_upgrader_contracts::PackageSource;

use super::plugin_install::save_wporg_username;
use super::plugins::{Arg, ArgKind, Given, answered, check_args, list_param, param, string_param};
use super::themes::PREFIX;
use crate::builders::{add_query_arg, api_text, as_map, list_table_text, php_fields, relative_url};
use crate::value::{int_value, php_array, scalar_string, urlencode};
use crate::{
    BuilderFamily, ExtError, ExtensionPorts, ExtensionPortsFactory, PackageResult, PackageWrite,
    RestUpgraderSkin, Submitted, check_capability, failed, package_error, php_value, require,
    theme_card,
};

/// The Connection Information heading on the Themes pages.
const THEME_HEADING: u8 = 2;

/// The text of `install_permissions_check()`.
const CANNOT_INSTALL: &str = "Sorry, you are not allowed to install themes on this site.";

/// The text parameters of `themes/directory`, in the order `get_directory()` reads them; each is sanitized with
/// `sanitize_text_field()` and not type-checked.
const TEXT_PARAMS: [&str; 5] = ["browse", "search", "author", "user", "theme"];

/// `themes/directory`'s checked arguments.
const DIRECTORY_ARGS: [Arg; 2] = [
    Arg {
        name: "tag",
        kind: ArgKind::StringList,
        required: false,
    },
    Arg {
        name: "page",
        kind: ArgKind::Integer { minimum: 1 },
        required: false,
    },
];

/// `themes/install`'s arguments.
const INSTALL_ARGS: [Arg; 4] = [
    Arg {
        name: "slug",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "credentials",
        kind: ArgKind::Credentials,
        required: false,
    },
    Arg {
        name: "screen",
        kind: ArgKind::String,
        required: false,
    },
    Arg {
        name: "query",
        kind: ArgKind::Object,
        required: false,
    },
];

/// `themes/favorites-user`'s arguments.
const FAVORITES_ARGS: [Arg; 1] = [Arg {
    name: "user",
    kind: ArgKind::String,
    required: true,
}];

/// `install_permissions_check()`: a signed-in user with `install_themes`.
fn install_permission(p: &ExtensionPorts, call: &AdminCall) -> Result<(), ExtError> {
    check_capability(
        p,
        call.user.filter(|u| *u > 0),
        "install_themes",
        &[],
        CANNOT_INSTALL,
        "theme_install_forbidden",
    )
}

/// The handler of `ss-admin-api/themes-directory`.
pub(crate) struct DirectoryRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for DirectoryRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = check_args(&p, call, &DIRECTORY_ARGS)
            .and_then(|()| install_permission(&p, call))
            .and_then(|()| query_directory(&p, call))
            .map(AdminReply::ok);
        Ok(answered(&p, Given::Checked(answer)))
    }
}

/// `get_directory( $request )`: the request theme.js sends, as `wp_admin_query_theme_directory()` reads it. Without
/// the `extension-directory` area, the answer with nothing in it and `unavailable`, nothing called; without
/// `themes`, the cards read nothing as installed and `themes` is listed.
fn query_directory(p: &ExtensionPorts, call: &AdminCall) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    let Some(directory) = p.directory.as_ref() else {
        let mut answer = page(1, 0, 0, Vec::new());
        answer.insert(
            "unavailable".to_owned(),
            Value::List(vec![Value::from("extension-directory")]),
        );
        return Ok(Value::Map(answer));
    };

    // `wp_parse_args( $request, [ 'per_page' => 20, 'fields' => [ 'reviews_url' => true ] ] )`: the defaults' keys
    // first, the request's values over them.
    let mut args = IndexMap::from([
        ("per_page".to_owned(), Value::Int(100)),
        (
            "fields".to_owned(),
            Value::map([("reviews_url", Value::Bool(true))]),
        ),
    ]);
    for key in TEXT_PARAMS {
        let value = param(call, key)
            .and_then(scalar_string)
            .map(|text| h.sanitize_text_field(&text))
            .unwrap_or_default();
        if !value.is_empty() {
            args.insert(key.to_owned(), Value::from(value));
        }
    }
    if param(call, "tag").is_some() {
        let tags: Vec<Value> = list_param(call, "tag")
            .iter()
            .map(|tag| h.sanitize_text_field(tag))
            .filter(|tag| !tag.is_empty())
            .map(Value::from)
            .collect();
        if !tags.is_empty() {
            args.insert("tag".to_owned(), Value::List(tags));
        }
    }
    if let Some(page) = param(call, "page") {
        args.insert("page".to_owned(), Value::Int(int_value(page)));
    }

    // The Favorites browse without a user: the stored WordPress.org username.
    if args.get("browse") == Some(&Value::from("favorites")) && !args.contains_key("user") {
        let user = h.user_option("wporg_favorites");
        if !user.is_empty() && user != "0" {
            args.insert("user".to_owned(), Value::from(user));
        }
    }
    let browse = args
        .get("browse")
        .and_then(scalar_string)
        .unwrap_or_else(|| "search".to_owned());
    let args = p
        .hooks
        .apply_filters(
            &format!("install_themes_table_api_args_{browse}"),
            &[Value::Map(args)],
        )
        .map_err(|failure| failed(p, failure))?;

    let api = directory.query_themes(&php_array(&args)).map_err(|error| {
        // `is_array( $data ) && isset( $data['status'] ) ? (int) $data['status'] : 500`.
        let status = match &error.data {
            PhpValue::Array(_) => php_value(&error.data)
                .get("status")
                .filter(|status| **status != Value::Null)
                .map_or(500, |status| {
                    u16::try_from(int_value(status)).unwrap_or(500)
                }),
            _ => 500,
        };
        ExtError::new(&error.code, list_table_text(h, &error.message), status)
    })?;
    let installed = match p.themes.as_ref() {
        Some(themes) => themes.installed_folders(),
        None => Vec::new(),
    };

    // `$api->info` and `$api->themes`: only an object has them; only an object theme is a card.
    let (info, themes) = match &api {
        PhpValue::Object { properties, .. } => {
            let property = |name: &str| {
                properties
                    .iter()
                    .find(|(key, _)| *key == PhpKey::Str(name.as_bytes().to_vec()))
                    .map(|(_, value)| value)
            };
            let info = property("info")
                .map(|info| as_map(php_value(info)))
                .unwrap_or_default();
            let themes: Vec<&PhpValue> = match property("themes") {
                Some(
                    PhpValue::Array(items)
                    | PhpValue::Object {
                        properties: items, ..
                    },
                ) => items.iter().map(|(_, theme)| theme).collect(),
                _ => Vec::new(),
            };
            (info, themes)
        }
        _ => (IndexMap::new(), Vec::new()),
    };
    let cards = themes
        .into_iter()
        .filter(|theme| matches!(theme, PhpValue::Object { .. }))
        .map(|theme| theme_card(p, &php_value(theme), &installed))
        .collect();
    let number = |key: &str, default: i64| {
        info.get(key)
            .filter(|value| **value != Value::Null)
            .map_or(default, int_value)
    };
    let mut answer = page(
        number("page", 1),
        number("pages", 0),
        number("results", 0),
        cards,
    );
    if p.themes.is_none() {
        answer.insert(
            "unavailable".to_owned(),
            Value::List(vec![Value::from("themes")]),
        );
    }
    Ok(Value::Map(answer))
}

/// `{info: {page, pages, results}, themes}`.
fn page(page: i64, pages: i64, results: i64, themes: Vec<Value>) -> IndexMap<String, Value> {
    IndexMap::from([
        (
            "info".to_owned(),
            Value::map([
                ("page", Value::Int(page)),
                ("pages", Value::Int(pages)),
                ("results", Value::Int(results)),
            ]),
        ),
        ("themes".to_owned(), Value::List(themes)),
    ])
}

/// The handler of `ss-admin-api/themes-install`.
pub(crate) struct InstallRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for InstallRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let checked =
            check_args(&p, call, &INSTALL_ARGS).and_then(|()| install_permission(&p, call));
        if let Err(error) = checked {
            return Ok(answered(&p, Given::Checked(Err(error))));
        }
        let slug = p.helpers.sanitize_key(&string_param(call, "slug", ""));
        let user = call.user.filter(|u| *u > 0);
        PackageWrite {
            family: BuilderFamily::Theme,
            prefix: PREFIX,
            heading_level: THEME_HEADING,
            ports: &p,
        }
        .run_for_answer(call, "theme-install", "slug", &|submitted| {
            install_theme(&p, user, &slug, submitted)
        })
    }
}

/// `wp_admin_install_theme( $slug, $credentials )` with `_wp_admin_install_theme()`: `{slug, themeName, activate,
/// customize, blockTheme}`.
fn install_theme(
    p: &ExtensionPorts,
    user: Option<u64>,
    slug: &str,
    submitted: &Submitted,
) -> Result<IndexMap<String, Value>, ExtError> {
    let h = p.helpers.as_ref();
    let slug = h.sanitize_key(slug);
    if slug.is_empty() {
        return Err(ExtError::new(
            "no_theme_specified",
            h.translate("No theme specified.", None),
            400,
        ));
    }
    let directory = require(&p.directory, "extension-directory")?;
    let upgrader = require(&p.upgrader, "upgrader")?;
    let themes = require(&p.themes, "themes")?;

    let api = directory
        .theme_information(&slug, &php_fields(&[("sections", false)]))
        .map_err(|error| ExtError::new(&error.code, error.message, 500))?;
    let status = IndexMap::from([
        ("install".to_owned(), Value::from("theme")),
        ("slug".to_owned(), Value::from(slug.as_str())),
    ]);
    // `$api->download_link`: only an object has it.
    let link = match &api {
        PhpValue::Object { .. } => api_text(&php_value(&api), "download_link"),
        _ => String::new(),
    };

    let skin = RestUpgraderSkin::new(
        p,
        submitted.clone(),
        "",
        "",
        false,
        Some(api),
        THEME_HEADING,
    );
    let outcome = upgrader.install_theme(&PackageSource::Url(link), "", &skin);
    let result = match (&outcome.skin_result, outcome.installed) {
        (_, true) => PackageResult::Ok,
        (Some(error), false) => PackageResult::Error(error),
        (None, false) => PackageResult::NotConnected,
    };
    if let Some(error) = package_error(&skin, result, outcome.skin_result.as_ref(), status) {
        return Err(error);
    }

    // `wp_get_theme( $slug )`: a theme that is not there is named after its folder.
    let theme = themes.get(&slug);
    let name = theme
        .as_ref()
        .map_or_else(|| slug.clone(), |theme| theme.name.clone());
    let can = |cap: &str| p.identity.can(user, cap, &[]);
    let activate = if can("switch_themes") && !p.multisite {
        Value::map([(
            "request",
            Value::map([
                ("method", Value::from("POST")),
                ("route", Value::from("themes/activate")),
                (
                    "body",
                    Value::map([("stylesheet", Value::from(slug.as_str()))]),
                ),
            ]),
        )])
    } else {
        Value::Null
    };
    let block_theme = theme.as_ref().is_some_and(|theme| theme.is_block_theme);
    let customize = if !p.multisite && can("edit_theme_options") && can("customize") {
        // `network_admin_url( 'theme-install.php', 'relative' )`: `admin_url()` on a single site.
        let back = relative_url(&h.admin_url_to("theme-install.php"));
        let url = add_query_arg(&h.customize_url(&slug), "return", &urlencode(&back));
        let target =
            speedyspec_admin::redirect_target(&h.html_entity_decode(&url), &h.admin_url(), h);
        Value::map([(
            "path",
            target
                .redirect
                .or(target.location)
                .map_or(Value::Null, Value::from),
        )])
    } else {
        Value::Null
    };
    Ok(IndexMap::from([
        ("slug".to_owned(), Value::from(slug)),
        ("themeName".to_owned(), Value::from(name)),
        ("activate".to_owned(), activate),
        ("customize".to_owned(), customize),
        ("blockTheme".to_owned(), Value::Bool(block_theme)),
    ]))
}

/// The handler of `ss-admin-api/themes-favorites-user`.
pub(crate) struct FavoritesRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for FavoritesRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = (|| {
            check_args(&p, call, &FAVORITES_ARGS)?;
            install_permission(&p, call)?;
            save_wporg_username(
                &p,
                PREFIX,
                call.user.unwrap_or_default(),
                &string_param(call, "user", ""),
                "theme-install.php?browse=favorites",
                "theme-install.php",
            )
        })();
        Ok(answered(&p, Given::Checked(answer)))
    }
}
