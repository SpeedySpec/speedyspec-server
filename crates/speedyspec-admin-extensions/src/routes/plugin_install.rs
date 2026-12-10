//! Add Plugins' routes (`WP_REST_Admin_Plugin_Install_Controller`, `EP/class-wp-rest-admin-plugin-install-controller.php`):
//!
//! - `POST plugins/install` (operation `ss-admin-api/plugins-install`): Install Now (`install_package()`,
//!   `wp_admin_install_plugin()`, `_wp_admin_install_plugin()` and `_wp_admin_plugin_activation_offer()`,
//!   `AD/package-actions.php:264,313,396`): the package is only `plugins_api()`'s download link for the slug, run by
//!   [`PackageWrite`] with the request's credentials; the answer `{slug, pluginName, plugin, activate}` with the
//!   screen's part (`plugin-install` by default) for the installed file.
//! - `GET plugins/information` (plain): the plugin information dialog (`wp_admin_get_plugin_information()`,
//!   `AD/plugin-install-page.php:1049`), not a write.
//! - `POST plugins/favorites-user` (plain): the Favorites tab's username (`wp_admin_save_wporg_username()`,
//!   `AD/package-actions.php:731`), stored as the current user's `wporg_favorites` meta.
//!
//! The checks come in this order: the arguments, as the REST server checks them; the signed-in user and the route's
//! capabilities; the screen's builder (install); then, in the install, the slug and the areas
//! (`extension-directory`, `upgrader`, `plugins`), each before anything is installed.

use indexmap::IndexMap;
use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId, UpdateOutcome};
use speedyspec_wp_plugins_contracts::Plugins;
use speedyspec_wp_upgrader_contracts::PackageSource;

use super::packages::{installed_plugin_slugs, required_slugs};
use super::plugins::{Arg, ArgKind, Given, PREFIX, answered, check_args, string_param};
use crate::builders::{
    action_button, api_text, as_map, card_unavailable, http_url, inline_markup, install_button,
    install_status, list_table_text, php_fields, php_string, star_rating, tested,
};
use crate::value::{float_value, int_value, is_empty, ucwords};
use crate::{
    BuilderFamily, ExtError, ExtensionHelpers, ExtensionPorts, ExtensionPortsFactory, KsesList,
    PackageResult, PackageWrite, RestUpgraderSkin, Submitted, check_capability, not_logged_in,
    package_error, php_value, require,
};

/// The Connection Information heading on the Plugins pages.
const PLUGIN_HEADING: u8 = 1;

/// `plugins/install`'s arguments.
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

/// `plugins/information`'s arguments.
const INFORMATION_ARGS: [Arg; 2] = [
    Arg {
        name: "slug",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "section",
        kind: ArgKind::String,
        required: false,
    },
];

/// `plugins/favorites-user`'s arguments.
const FAVORITES_ARGS: [Arg; 1] = [Arg {
    name: "user",
    kind: ArgKind::String,
    required: true,
}];

/// The text of `install_permissions_check()`.
const CANNOT_INSTALL: &str = "Sorry, you are not allowed to install plugins on this site.";

/// The tags `install_plugin_information()` keeps in the dialog's texts.
const INFORMATION_MARKUP: KsesList<'static> = KsesList::Tags(&[
    ("a", &["href", "title", "target"]),
    ("abbr", &["title"]),
    ("acronym", &["title"]),
    ("code", &[]),
    ("pre", &[]),
    ("em", &[]),
    ("strong", &[]),
    ("div", &["class"]),
    ("span", &["class"]),
    ("p", &[]),
    ("br", &[]),
    ("ul", &[]),
    ("ol", &[]),
    ("li", &[]),
    ("h1", &[]),
    ("h2", &[]),
    ("h3", &[]),
    ("h4", &[]),
    ("h5", &[]),
    ("h6", &[]),
    ("img", &["src", "class", "alt"]),
    ("blockquote", &["cite"]),
]);

/// The handler of `ss-admin-api/plugins-install`.
pub(crate) struct InstallRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for InstallRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let checked = check_args(&p, call, &INSTALL_ARGS).and_then(|()| {
            check_capability(
                &p,
                call.user.filter(|u| *u > 0),
                "install_plugins",
                &[],
                CANNOT_INSTALL,
                "plugin_forbidden",
            )
        });
        if let Err(error) = checked {
            return Ok(answered(&p, Given::Checked(Err(error))));
        }
        let slug = string_param(call, "slug", "");
        let user = call.user.filter(|u| *u > 0);
        PackageWrite {
            family: BuilderFamily::Plugin,
            prefix: PREFIX,
            heading_level: PLUGIN_HEADING,
            ports: &p,
        }
        .run_for_answer(call, "plugin-install", "plugin", &|submitted| {
            install_plugin(&p, user, &slug, submitted)
        })
    }
}

/// `wp_admin_install_plugin( $slug, $credentials )` with `_wp_admin_install_plugin()`: `{slug, pluginName, plugin,
/// activate}`.
fn install_plugin(
    p: &ExtensionPorts,
    user: Option<u64>,
    slug: &str,
    submitted: &Submitted,
) -> Result<IndexMap<String, Value>, ExtError> {
    let h = p.helpers.as_ref();
    let slug = h.sanitize_key(slug);
    if slug.is_empty() {
        return Err(ExtError::new(
            "no_plugin_specified",
            h.translate("No plugin specified.", None),
            400,
        ));
    }
    let directory = require(&p.directory, "extension-directory")?;
    let upgrader = require(&p.upgrader, "upgrader")?;
    let plugins = require(&p.plugins, "plugins")?;

    let api = directory
        .plugin_information(&slug, &php_fields(&[("sections", false)]))
        .map_err(|error| ExtError::new(&error.code, error.message, 500))?;
    let api = Value::Map(as_map(php_value(&api)));
    let mut status = IndexMap::from([
        ("install".to_owned(), Value::from("plugin")),
        ("slug".to_owned(), Value::from(slug.as_str())),
        (
            "pluginName".to_owned(),
            api.get("name").cloned().unwrap_or(Value::Null),
        ),
    ]);

    let skin = RestUpgraderSkin::new(p, submitted.clone(), "", "", false, None, PLUGIN_HEADING);
    let outcome = upgrader.install_plugin(
        &PackageSource::Url(api_text(&api, "download_link")),
        "",
        &skin,
    );
    let result = match (&outcome.skin_result, outcome.installed) {
        (_, true) => PackageResult::Ok,
        (Some(error), false) => PackageResult::Error(error),
        (None, false) => PackageResult::NotConnected,
    };
    if let Some(error) = package_error(&skin, result, outcome.skin_result.as_ref(), status.clone())
    {
        return Err(error);
    }

    let file = install_status(p, &api, false).file.unwrap_or_default();
    status.insert("plugin".to_owned(), Value::from(file.as_str()));
    let activate = activation_offer(p, plugins.as_ref(), user, &file)?;
    Ok(IndexMap::from([
        ("slug".to_owned(), Value::from(slug)),
        (
            "pluginName".to_owned(),
            status.shift_remove("pluginName").unwrap_or(Value::Null),
        ),
        ("plugin".to_owned(), Value::from(file)),
        ("activate".to_owned(), activate),
    ]))
}

/// `_wp_admin_plugin_activation_offer( $plugin )`: `null` without `activate_plugin` for the file or when it is
/// already active; else `{allowed, reason}`, not allowed while a plugin it requires is missing or inactive (the
/// slugs named, sorted).
fn activation_offer(
    p: &ExtensionPorts,
    plugins: &dyn Plugins,
    user: Option<u64>,
    file: &str,
) -> Result<Value, ExtError> {
    let active = |file: &str| {
        plugins
            .validate(file)
            .is_ok_and(|plugin| plugins.is_active(&plugin))
    };
    if file.is_empty()
        || !p
            .identity
            .can(user, "activate_plugin", &[Value::from(file)])
        || active(file)
    {
        return Ok(Value::Null);
    }
    let installed = plugins.all();
    let files = installed_plugin_slugs(&installed);
    let requires = installed
        .iter()
        .find(|data| data.file == file)
        .map(|data| data.requires_plugins.clone())
        .unwrap_or_default();
    let inactive: Vec<String> = required_slugs(p, &requires)?
        .into_iter()
        .filter(|slug| files.get(slug.as_str()).is_none_or(|file| !active(file)))
        .collect();
    if inactive.is_empty() {
        return Ok(Value::map([
            ("allowed", Value::Bool(true)),
            ("reason", Value::Null),
        ]));
    }
    Ok(Value::map([
        ("allowed", Value::Bool(false)),
        (
            "reason",
            Value::from(
                p.helpers
                    .translate("The following plugins must be activated first: %s.", None)
                    .replacen("%s", &inactive.join(", "), 1),
            ),
        ),
    ]))
}

/// The handler of `ss-admin-api/plugins-information`.
pub(crate) struct InformationRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for InformationRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = (|| {
            check_args(&p, call, &INFORMATION_ARGS)?;
            check_capability(
                &p,
                call.user.filter(|u| *u > 0),
                "install_plugins",
                &[],
                CANNOT_INSTALL,
                "plugin_forbidden",
            )?;
            let slug = string_param(call, "slug", "");
            let section = string_param(call, "section", "description");
            plugin_information(&p, &slug, &section).map(AdminReply::ok)
        })();
        Ok(answered(&p, Given::Checked(answer)))
    }
}

/// `wp_admin_get_plugin_information( $slug, $section )`: the dialog's data, from
/// `plugins_api( 'plugin_information' )`, as `install_plugin_information()` decides it. The API's error keeps its
/// message as inline markup, 500. Without the `extension-directory` area, the same shape with every part empty and
/// `unavailable`; without `plugins` (or `updates`) the button is read without them and they are listed.
fn plugin_information(p: &ExtensionPorts, slug: &str, section: &str) -> Result<Value, ExtError> {
    let h = p.helpers.as_ref();
    let t = |text: &str, context: Option<&str>| h.translate(text, context);
    let Some(directory) = p.directory.as_ref() else {
        let mut answer = information(slug, "", "", Value::Null, Vec::new(), empty_facts());
        answer.insert(
            "unavailable".to_owned(),
            Value::List(vec![Value::from("extension-directory")]),
        );
        return Ok(Value::Map(answer));
    };
    let api = directory
        .plugin_information(slug, &PhpValue::Array(Vec::new()))
        .map_err(|error| ExtError::new(&error.code, inline_markup(h, &error.message), 500))?;
    // `(object) $api`.
    let mut api = match php_value(&api) {
        Value::Map(map) => map,
        Value::List(items) => as_map(Value::List(items)),
        Value::Null => IndexMap::new(),
        scalar => IndexMap::from([("scalar".to_owned(), scalar)]),
    };

    let mut contents: IndexMap<String, String> = IndexMap::new();
    for (name, content) in as_map(api.get("sections").cloned().unwrap_or(Value::Null)) {
        contents.insert(name, h.kses(&php_string(&content), &INFORMATION_MARKUP));
    }
    for key in [
        "version",
        "author",
        "requires",
        "tested",
        "homepage",
        "downloaded",
        "slug",
    ] {
        if let Some(value) = api.get_mut(key)
            && *value != Value::Null
        {
            *value = Value::from(h.kses(&php_string(value), &INFORMATION_MARKUP));
        }
    }
    let api = Value::Map(api);
    let api_slug = api
        .get("slug")
        .filter(|s| **s != Value::Null)
        .map_or_else(|| slug.to_owned(), php_string);
    let section = if section.is_empty() || !contents.contains_key(section) {
        contents.keys().next().cloned().unwrap_or_default()
    } else {
        section.to_owned()
    };

    let ratings = as_map(api.get("ratings").cloned().unwrap_or(Value::Null));
    let rated = ratings.values().map(float_value).sum::<f64>() != 0.0;
    let mut sections = Vec::new();
    for (name, content) in &contents {
        if name == "reviews" && (ratings.is_empty() || !rated) {
            continue;
        }
        let content = h.links_add_base_url(
            content,
            &format!("https://wordpress.org/plugins/{api_slug}/"),
        );
        let title = match name.as_str() {
            "description" => t("Description", Some("Plugin installer section title")),
            "installation" => t("Installation", Some("Plugin installer section title")),
            "faq" => t("FAQ", Some("Plugin installer section title")),
            "screenshots" => t("Screenshots", Some("Plugin installer section title")),
            "changelog" => t("Changelog", Some("Plugin installer section title")),
            "reviews" => t("Reviews", Some("Plugin installer section title")),
            "other_notes" => t("Other Notes", Some("Plugin installer section title")),
            other => ucwords(&other.replace('_', " ")),
        };
        sections.push(Value::map([
            ("name", Value::from(name.as_str())),
            ("title", Value::from(title)),
            ("html", Value::from(h.links_add_target(&content, "_blank"))),
        ]));
    }

    let banners = api.get("banners").cloned().unwrap_or(Value::Null);
    let banner = |size: &str| banners.get(size).filter(|b| !is_empty(b));
    let banners = if !is_empty(&banners) && (banner("low").is_some() || banner("high").is_some()) {
        let pick = |first: &str, second: &str| {
            let url = banner(first).or_else(|| banners.get(second));
            http_url(h, &url.map(php_string).unwrap_or_default())
        };
        Value::map([("low", pick("low", "high")), ("high", pick("high", "low"))])
    } else {
        Value::Null
    };

    let compatible_php = h.php_version_compatible(&api_text(&api, "requires_php"));
    let compatible_wp = h.wp_version_compatible(&api_text(&api, "requires"));
    let tested_wp = tested(h, &api);

    let user = Some(h.current_user()).filter(|user| *user > 0);
    let can = |cap: &str| p.identity.can(user, cap, &[]);
    let downloadable = api.get("download_link").is_some_and(|l| !is_empty(l));
    let button = if downloadable && (can("install_plugins") || can("update_plugins")) {
        let button = action_button(
            p,
            &api_text(&api, "name"),
            &api,
            compatible_php,
            compatible_wp,
        );
        install_button(h, &button, compatible_php && compatible_wp)
    } else {
        Value::Null
    };

    let mut answer = information(
        &api_slug,
        &list_table_text(h, &api_text(&api, "name")),
        &section,
        banners,
        sections,
        facts(p, &api),
    );
    answer.insert("rating".to_owned(), rating(h, &api, &api_slug));
    answer.insert("contributors".to_owned(), contributors(h, &api));
    answer.insert(
        "notices".to_owned(),
        notices(p, compatible_php, compatible_wp, tested_wp),
    );
    answer.insert("button".to_owned(), button);
    let unavailable = card_unavailable(p);
    if !unavailable.is_empty() {
        answer.insert(
            "unavailable".to_owned(),
            Value::List(unavailable.into_iter().map(Value::from).collect()),
        );
    }
    Ok(Value::Map(answer))
}

/// The dialog's data in its order, the rating, contributors, notices and button empty.
fn information(
    slug: &str,
    name: &str,
    section: &str,
    banners: Value,
    sections: Vec<Value>,
    facts: Value,
) -> IndexMap<String, Value> {
    IndexMap::from([
        ("slug".to_owned(), Value::from(slug)),
        ("name".to_owned(), Value::from(name)),
        ("section".to_owned(), Value::from(section)),
        ("banners".to_owned(), banners),
        ("sections".to_owned(), Value::List(sections)),
        ("facts".to_owned(), facts),
        ("rating".to_owned(), Value::Null),
        ("contributors".to_owned(), Value::List(Vec::new())),
        ("notices".to_owned(), Value::List(Vec::new())),
        ("button".to_owned(), Value::Null),
    ])
}

/// The facts' names, in order.
const FACTS: [&str; 10] = [
    "version",
    "author",
    "lastUpdated",
    "requires",
    "tested",
    "requiresPhp",
    "activeInstalls",
    "homepage",
    "wporgUrl",
    "donate",
];

/// Every fact `null`.
fn empty_facts() -> Value {
    Value::Map(
        FACTS
            .iter()
            .map(|fact| ((*fact).to_owned(), Value::Null))
            .collect(),
    )
}

/// `_wp_admin_plugin_information_facts( $api )`.
fn facts(p: &ExtensionPorts, api: &Value) -> Value {
    let h = p.helpers.as_ref();
    let t = |text: &str| h.translate(text, None);
    let filled = |key: &str| api.get(key).filter(|v| !is_empty(v)).map(php_string);
    let installs = api
        .get("active_installs")
        .filter(|v| **v != Value::Null)
        .map(|installs| {
            let installs = float_value(installs);
            if installs >= 1_000_000.0 {
                let millions = (installs / 1_000_000.0).floor();
                h.translate_plural(
                    "%s+ Million",
                    "%s+ Million",
                    millions as i64,
                    Some("Active plugin installations"),
                )
                .replacen("%s", &h.number_format_i18n(millions), 1)
            } else if installs < 10.0 {
                h.translate("Less Than 10", Some("Active plugin installations"))
            } else {
                format!("{}+", h.number_format_i18n(installs))
            }
        });
    let or_higher = |version: String| {
        Value::from(t("%s or higher").replacen("%s", &list_table_text(h, &version), 1))
    };
    let text =
        |value: Option<String>, make: &dyn Fn(String) -> Value| value.map_or(Value::Null, make);
    let wporg = match (filled("slug"), filled("external")) {
        (Some(slug), None) => http_url(
            h,
            &format!("{}{slug}/", t("https://wordpress.org/plugins/")),
        ),
        _ => Value::Null,
    };
    Value::Map(IndexMap::from([
        (
            "version".to_owned(),
            text(filled("version"), &|v| Value::from(list_table_text(h, &v))),
        ),
        (
            "author".to_owned(),
            text(filled("author"), &|v| Value::from(inline_markup(h, &v))),
        ),
        (
            "lastUpdated".to_owned(),
            text(filled("last_updated"), &|v| {
                Value::from(t("%s ago").replacen("%s", &h.human_time_diff(h.strtotime(&v)), 1))
            }),
        ),
        ("requires".to_owned(), text(filled("requires"), &or_higher)),
        (
            "tested".to_owned(),
            text(filled("tested"), &|v| Value::from(list_table_text(h, &v))),
        ),
        (
            "requiresPhp".to_owned(),
            text(filled("requires_php"), &or_higher),
        ),
        (
            "activeInstalls".to_owned(),
            installs.map_or(Value::Null, Value::from),
        ),
        (
            "homepage".to_owned(),
            text(filled("homepage"), &|v| {
                http_url(h, &h.html_entity_decode(&v))
            }),
        ),
        ("wporgUrl".to_owned(), wporg),
        (
            "donate".to_owned(),
            text(filled("donate_link"), &|v| http_url(h, &v)),
        ),
    ]))
}

/// `_wp_admin_plugin_information_rating( $api, $slug )`: the average's stars and the reviews by star; `null`
/// without a rating.
fn rating(h: &dyn ExtensionHelpers, api: &Value, slug: &str) -> Value {
    let Some(average) = api.get("rating").filter(|r| !is_empty(r)) else {
        return Value::Null;
    };
    let number = api.get("num_ratings").map_or(0, int_value);
    let ratings = as_map(api.get("ratings").cloned().unwrap_or(Value::Null));
    let mut breakdown = Vec::new();
    if ratings.values().map(float_value).sum::<f64>() > 0.0 {
        for (key, count) in &ratings {
            let stars = int_value(&Value::from(key.as_str()));
            let count_text = h.number_format_i18n(float_value(count));
            // `92 * ( $number ? ( $ratecount / $number ) : 0 )`: an integer when the division is exact.
            let width = match (number, count) {
                (0, _) => Value::Int(0),
                (n, Value::Int(c)) if c % n == 0 => Value::Int(92 * (c / n)),
                (n, c) => Value::Float(92.0 * (float_value(c) / n as f64)),
            };
            breakdown.push(Value::map([
                ("stars", Value::Int(stars)),
                ("count", Value::Int(int_value(count))),
                ("countText", Value::from(count_text.as_str())),
                (
                    "text",
                    Value::from(
                        h.translate_plural("%d star", "%d stars", stars, None)
                            .replacen("%d", &stars.to_string(), 1),
                    ),
                ),
                (
                    "label",
                    Value::from(
                        h.translate_plural(
                            "Reviews with %1$d star: %2$s. Opens in a new tab.",
                            "Reviews with %1$d stars: %2$s. Opens in a new tab.",
                            stars,
                            None,
                        )
                        .replacen("%1$d", &stars.to_string(), 1)
                        .replacen("%2$s", &count_text, 1),
                    ),
                ),
                (
                    "url",
                    Value::from(format!(
                        "https://wordpress.org/support/plugin/{slug}/reviews/?filter={key}"
                    )),
                ),
                ("width", width),
            ]));
        }
    }
    let mut rating = star_rating(h, average, number);
    rating.insert(
        "based".to_owned(),
        Value::from(
            h.translate_plural(
                "(based on %s rating)",
                "(based on %s ratings)",
                number,
                None,
            )
            .replacen("%s", &h.number_format_i18n(number as f64), 1),
        ),
    );
    rating.insert("count".to_owned(), Value::Int(number));
    rating.insert("breakdown".to_owned(), Value::List(breakdown));
    Value::Map(rating)
}

/// `_wp_admin_plugin_information_contributors( $api )`.
fn contributors(h: &dyn ExtensionHelpers, api: &Value) -> Value {
    let contributors = as_map(api.get("contributors").cloned().unwrap_or(Value::Null))
        .into_iter()
        .map(|(username, details)| {
            let details = Value::Map(as_map(details));
            let name = details
                .get("display_name")
                .filter(|n| !is_empty(n))
                .map_or(username, php_string);
            Value::map([
                ("name", Value::from(name)),
                ("url", http_url(h, &api_text(&details, "profile"))),
                (
                    "avatar",
                    http_url(h, &set_query_arg(&api_text(&details, "avatar"), "s", "36")),
                ),
            ])
        })
        .collect();
    Value::List(contributors)
}

/// `add_query_arg( $key, $value, $url )`: the argument's value replaced where the address has it, else appended,
/// before a fragment.
fn set_query_arg(url: &str, key: &str, value: &str) -> String {
    let (base, fragment) = match url.split_once('#') {
        Some((base, fragment)) => (base, format!("#{fragment}")),
        None => (url, String::new()),
    };
    let (path, query) = match base.split_once('?') {
        Some((path, query)) => (path, query),
        None => (base, ""),
    };
    let mut pairs: Vec<String> = query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(str::to_owned)
        .collect();
    let arg = format!("{key}={value}");
    match pairs
        .iter_mut()
        .find(|pair| pair.split('=').next() == Some(key))
    {
        Some(pair) => *pair = arg,
        None => pairs.push(arg),
    }
    format!("{path}?{}{fragment}", pairs.join("&"))
}

/// `_wp_admin_plugin_information_notices( $compatible_php, $compatible_wp, $tested_wp )`.
fn notices(
    p: &ExtensionPorts,
    compatible_php: bool,
    compatible_wp: bool,
    tested_wp: bool,
) -> Value {
    let h = p.helpers.as_ref();
    let t = |text: &str| h.translate(text, None);
    let user = Some(h.current_user()).filter(|user| *user > 0);
    let can = |cap: &str| p.identity.can(user, cap, &[]);
    let notice = |kind: &str, message: &str| {
        Value::map([
            ("type", Value::from(kind)),
            ("message", Value::from(inline_markup(h, message))),
        ])
    };
    let mut notices = Vec::new();
    if !compatible_php {
        let mut message = t(
            "<strong>Error:</strong> This plugin <strong>requires a newer version of PHP</strong>.",
        );
        if can("update_php") {
            message.push(' ');
            message.push_str(
                &t(r#"<a href="%s" target="_blank">Click here to learn more about updating PHP</a>."#)
                    .replacen("%s", &h.esc_url(&h.update_php_url()), 1),
            );
            message.push_str(&h.update_php_annotation(" <em>", "</em>"));
        }
        notices.push(notice("error", &message));
    }
    if !tested_wp {
        notices.push(notice(
            "warning",
            &t("<strong>Warning:</strong> This plugin <strong>has not been tested</strong> with your current version of WordPress."),
        ));
    } else if !compatible_wp {
        let mut message = t(
            "<strong>Error:</strong> This plugin <strong>requires a newer version of WordPress</strong>.",
        );
        if can("update_core") {
            message.push(' ');
            message.push_str(
                &t(r#"<a href="%s" target="_parent">Click here to update WordPress</a>."#)
                    .replacen("%s", &h.esc_url(&h.admin_url_to("update-core.php")), 1),
            );
        }
        notices.push(notice("error", &message));
    }
    Value::List(notices)
}

/// The handler of `ss-admin-api/plugins-favorites-user`.
pub(crate) struct FavoritesRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for FavoritesRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        Ok(answered(&p, Given::Checked(save_favorites_user(&p, call))))
    }
}

/// `favorites_permissions_check()` and `save_favorites_user()`: `wp_admin_save_wporg_username( $user )` under the
/// write runner, `{saved, redirect, location}` to the Favorites tab.
fn save_favorites_user(p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
    let h = p.helpers.as_ref();
    check_args(p, call, &FAVORITES_ARGS)?;
    let Some(current) = call.user.filter(|u| *u > 0) else {
        return Err(not_logged_in(h));
    };
    let can = |cap: &str| p.identity.can(Some(current), cap, &[]);
    if !can("install_themes") && !can("install_plugins") {
        return Err(ExtError::new(
            "plugin_forbidden",
            h.translate("Sorry, you are not allowed to do that.", None),
            403,
        ));
    }
    let username = string_param(call, "user", "");
    save_wporg_username(
        p,
        PREFIX,
        current,
        &username,
        "plugin-install.php?tab=favorites",
        "plugin-install.php",
    )
}

/// `wp_admin_save_wporg_username( $user )` for the signed-in `current` user, under the write runner (`prefix`'s
/// codes), past the route's own permission check: `{saved, redirect, location}`, `saved` as `update_user_meta()`
/// answers (the new meta ID, `true` for a change, `false` for none), the target `favorites` in the admin
/// (`fallback` when it is not allowed).
pub(super) fn save_wporg_username(
    p: &ExtensionPorts,
    prefix: &str,
    current: u64,
    username: &str,
    favorites: &str,
    fallback: &str,
) -> Result<AdminReply, ExtError> {
    let h = p.helpers.as_ref();
    let saved = p.writes.run(prefix, true, &mut || {
        if username.is_empty() || username == "0" {
            return Err(ExtError::new(
                "wporg_username_missing",
                h.translate("Please enter a username.", None),
                400,
            ));
        }
        let outcome = p
            .meta
            .update(
                &MetaType::new("user").expect("the user meta type has a name"),
                ObjectId(current),
                &MetaKey::from("wporg_favorites"),
                PhpValue::Str(username.as_bytes().to_vec()),
                None,
            )
            .map_err(|_| ExtError::php_exception("The user meta could not be stored."))?;
        Ok(match outcome {
            UpdateOutcome::Added(id) => Value::Int(i64::try_from(id.0).unwrap_or(i64::MAX)),
            UpdateOutcome::Updated => Value::Bool(true),
            UpdateOutcome::Unchanged | UpdateOutcome::Failed => Value::Bool(false),
        })
    });
    let saved = saved.map_err(|error| super::guarded::route_error(p, error))?;
    let target = redirect_target(&h.admin_url_to(favorites), &h.admin_url_to(fallback), h);
    let mut answer = IndexMap::from([("saved".to_owned(), saved)]);
    if let Value::Map(target) = target.to_value() {
        answer.extend(target);
    }
    Ok(AdminReply::ok(Value::Map(answer)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_args_are_set_or_appended() {
        assert_eq!(
            set_query_arg("https://g.test/a?s=96&d=mm", "s", "36"),
            "https://g.test/a?s=36&d=mm"
        );
        assert_eq!(
            set_query_arg("https://g.test/a", "s", "36"),
            "https://g.test/a?s=36"
        );
        assert_eq!(set_query_arg("", "s", "36"), "?s=36");
    }
}
