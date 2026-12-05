//! A theme of the directory as a card (`wp_admin_theme_directory_card()`, `wp-includes/admin/theme-install-page.php`),
//! shared by the `theme-install` builder and the theme directory route.

use speedyspec_admin::redirect_target;
use speedyspec_operation_contracts::Value;

use crate::value::{float_value, int_value, is_empty, rawurlencode, scalar_string, urlencode};
use crate::{ExtensionHelpers, ExtensionPorts, KsesList};

/// The tags `_wp_admin_inline_markup()` keeps: links with their `href`, `code`, `strong` and `em`.
pub(crate) const INLINE_MARKUP: KsesList<'static> = KsesList::Tags(&[
    ("a", &["href"]),
    ("code", &[]),
    ("strong", &[]),
    ("em", &[]),
]);

/// `wp_admin_theme_directory_card( $theme, $installed )`: the decisions the `tmpl-theme` and `tmpl-theme-preview`
/// templates make for a theme of `themes_api()`'s answer, with `installed` (the installed theme folders) and the
/// active theme.
///
/// The theme's texts are kses'd with `$allowedtags` (R10: the reference never loads `admin/theme-install.php` on its
/// REST path, so `$themes_allowedtags` is unset there). Addresses are http(s) only, else `null`; `previewUrl` is also
/// `null` on the site's own host (the admin's, the front end's or the site's). An unbound `themes` area reads as no
/// active theme and no block theme.
pub fn theme_card(p: &ExtensionPorts, theme: &Value, installed: &[String]) -> Value {
    let h = p.helpers.as_ref();
    let classic = Classic::of(p, theme, installed);
    let slug = text(theme, "slug");
    let name = list_table_text(h, &classic.name);
    let version = list_table_text(h, &classic.version);
    let is_in = installed.contains(&slug);
    let active = p
        .themes
        .as_ref()
        .is_some_and(|themes| themes.stylesheet() == slug);
    let compatible = classic.compatible_wp && classic.compatible_php;
    let path = classic.customize_url.as_ref().map(|url| {
        let target = redirect_target(
            &h.html_entity_decode(url),
            &h.admin_url_to("theme-install.php"),
            h,
        );
        target.redirect.or(target.location)
    });

    let mut button = Value::Null;
    let mut customize = Value::Null;
    let mut preview = Value::Null;
    let preview_button = || {
        Value::map([
            ("label", Value::from(h.translate("Preview", Some("verb")))),
            ("disabled", Value::Bool(!compatible)),
        ])
    };
    // As tmpl-theme decides it.
    if is_in {
        if classic.can_activate && !p.multisite {
            let action = match (compatible, active) {
                (false, _) => "cannot-activate",
                (true, true) => "active",
                (true, false) => "activate",
            };
            button = directory_button(h, action, &slug, &name);
        }
        if let Some(path) = path {
            let customize_link = |path: Option<String>, label: &str, disabled: bool| {
                Value::map([
                    ("path", path.map_or(Value::Null, Value::from)),
                    ("label", Value::from(h.translate(label, None))),
                    ("disabled", Value::Bool(disabled)),
                ])
            };
            if !compatible {
                customize = customize_link(None, "Live Preview", true);
            } else if active {
                customize = customize_link(path, "Customize", false);
            } else if !classic.block_theme {
                customize = customize_link(path, "Live Preview", false);
            }
        } else {
            preview = preview_button();
        }
    } else {
        let action = if compatible {
            "install"
        } else {
            "incompatible"
        };
        button = directory_button(h, action, &slug, &name);
        preview = preview_button();
    }

    let count = theme.get("num_ratings").map_or(0, int_value);
    let rated = theme.get("rating").is_some_and(|rating| !is_empty(rating));
    let stars_label = classic
        .stars
        .split_once(r#"<span class="screen-reader-text">"#)
        .and_then(|(_, rest)| rest.split_once("</span>"))
        .map_or("", |(label, _)| label);
    let screenshot = directory_url(h, &text(theme, "screenshot_url")).and_then(|screenshot| {
        directory_url(h, &format!("{screenshot}?ver={}", rawurlencode(&version)))
    });
    let rating_text = if rated {
        h.translate("(%s ratings)", None)
            .replacen("%s", &classic.num_ratings, 1)
    } else {
        h.translate("This theme has not been rated yet.", None)
    };
    let message = if compatible {
        Value::Null
    } else {
        Value::from(incompatible_message(
            p,
            classic.compatible_wp,
            classic.compatible_php,
        ))
    };

    Value::map([
        ("slug", Value::from(slug.as_str())),
        ("name", Value::from(name)),
        ("author", Value::from(list_table_text(h, &classic.author))),
        ("version", Value::from(version)),
        ("screenshot", screenshot.map_or(Value::Null, Value::from)),
        ("description", Value::from(classic.description)),
        (
            "rating",
            Value::map([
                ("value", Value::Float(rating_value(theme))),
                ("label", Value::from(list_table_text(h, stars_label))),
                ("count", Value::Int(count)),
                ("text", Value::from(rating_text)),
                ("rated", Value::Bool(rated)),
                (
                    "reviewsUrl",
                    directory_url(h, &text(theme, "reviews_url")).map_or(Value::Null, Value::from),
                ),
            ]),
        ),
        (
            "previewUrl",
            preview_url(h, &classic.preview_url).map_or(Value::Null, Value::from),
        ),
        (
            "compatibility",
            Value::map([
                ("wordpress", Value::Bool(classic.compatible_wp)),
                ("php", Value::Bool(classic.compatible_php)),
                ("message", message),
            ]),
        ),
        ("installed", Value::Bool(is_in)),
        ("active", Value::Bool(active)),
        ("blockTheme", Value::Bool(classic.block_theme)),
        ("button", button),
        ("customize", customize),
        ("preview", preview),
    ])
}

/// What `_wp_admin_theme_directory_classic()` adds to a theme for theme.js, as far as the card reads it.
struct Classic {
    /// `activate_url` is set: the user may switch themes.
    can_activate: bool,
    block_theme: bool,
    /// `customize_url`, when set.
    customize_url: Option<String>,
    name: String,
    author: String,
    version: String,
    description: String,
    stars: String,
    /// `number_format_i18n()` of the number of ratings.
    num_ratings: String,
    preview_url: String,
    compatible_wp: bool,
    compatible_php: bool,
}

impl Classic {
    fn of(p: &ExtensionPorts, theme: &Value, installed: &[String]) -> Classic {
        let h = p.helpers.as_ref();
        let user = Some(h.current_user()).filter(|user| *user > 0);
        let can = |cap: &str| p.identity.can(user, cap, &[]);
        let slug = text(theme, "slug");
        let can_activate = can("switch_themes");
        // We only care about installed themes.
        let block_theme = installed.contains(&slug)
            && p.themes
                .as_ref()
                .and_then(|themes| themes.get(&slug))
                .is_some_and(|theme| theme.is_block_theme);
        let customize_url =
            (!p.multisite && can("edit_theme_options") && can("customize")).then(|| {
                let base = if block_theme {
                    h.admin_url_to("site-editor.php")
                } else {
                    h.customize_url(&slug)
                };
                // `network_admin_url( 'theme-install.php', 'relative' )`: `admin_url()` on a single site.
                let back = relative_url(&h.admin_url_to("theme-install.php"));
                add_query_arg(&base, "return", &urlencode(&back))
            });
        let kses = |html: String| h.kses(&html, &KsesList::AllowedTags);
        let author = match theme.get("author") {
            Some(author @ Value::Map(_)) => text(author, "display_name"),
            Some(author) => scalar_string(author).unwrap_or_default(),
            None => String::new(),
        };
        let name = kses(text(theme, "name"));
        let author = kses(author);
        let version = kses(text(theme, "version"));
        let description = kses(text(theme, "description"));
        let rating = theme.get("rating").map_or(0.0, float_value);
        let number = theme.get("num_ratings").map_or(0, int_value);
        let stars = h.star_rating(rating, "percent", u64::try_from(number).unwrap_or(0));
        let num_ratings = h.number_format_i18n(theme.get("num_ratings").map_or(0.0, float_value));
        let preview_url = h.set_url_scheme(&text(theme, "preview_url"));
        // `is_*_version_compatible( $theme->requires ?? false )`: no requirement is empty, and compatible.
        let compatible_wp = h.wp_version_compatible(&text(theme, "requires"));
        let compatible_php = h.php_version_compatible(&text(theme, "requires_php"));
        Classic {
            can_activate,
            block_theme,
            customize_url,
            name,
            author,
            version,
            description,
            stars,
            num_ratings,
            preview_url,
            compatible_wp,
            compatible_php,
        }
    }
}

/// `_wp_admin_theme_directory_button( $action, $slug, $name )`: the card's main button as `tmpl-theme` prints it.
fn directory_button(h: &dyn ExtensionHelpers, action: &str, slug: &str, name: &str) -> Value {
    let named = |text: &str| Value::from(h.translate(text, Some("theme")).replacen("%s", name, 1));
    let (label, aria, request) = match action {
        "install" => (
            h.translate("Install", None),
            named("Install %s"),
            Some(("themes/install", "slug")),
        ),
        "incompatible" => (
            h.translate("Cannot Install", Some("theme")),
            named("Cannot Install %s"),
            None,
        ),
        "activate" => (
            h.translate("Activate", None),
            named("Activate %s"),
            Some(("themes/activate", "stylesheet")),
        ),
        "active" => (h.translate("Activated", Some("theme")), Value::Null, None),
        _ => (
            h.translate("Cannot Activate", Some("theme")),
            named("Cannot Activate %s"),
            None,
        ),
    };
    Value::map([
        ("action", Value::from(action)),
        ("label", Value::from(label)),
        ("ariaLabel", aria),
        ("disabled", Value::Bool(request.is_none())),
        (
            "request",
            request.map_or(Value::Null, |(route, field)| {
                Value::map([
                    ("method", Value::from("POST")),
                    ("route", Value::from(route)),
                    ("body", Value::map([(field, Value::from(slug))])),
                ])
            }),
        ),
    ])
}

/// `_wp_admin_theme_card_incompatible()`: the message of a theme that does not work with this WordPress or PHP, as
/// `themes.php` composes it for the current user (`update_core`, `update_php`), inline markup.
pub(crate) fn incompatible_message(p: &ExtensionPorts, wp: bool, php: bool) -> String {
    let h = p.helpers.as_ref();
    let user = Some(h.current_user()).filter(|user| *user > 0);
    let can = |cap: &str| p.identity.can(user, cap, &[]);
    let update_core = || h.admin_url_to("update-core.php");
    let update_php = || h.esc_url(&h.update_php_url());
    let annotation = || h.update_php_annotation("</p><p><em>", "</em>");
    let mut message;
    if !wp && !php {
        message = h.translate(
            "This theme does not work with your versions of WordPress and PHP.",
            None,
        );
        if can("update_core") && can("update_php") {
            message.push(' ');
            message.push_str(
                &h.translate(
                    r#"<a href="%1$s">Please update WordPress</a>, and then <a href="%2$s">learn more about updating PHP</a>."#,
                    None,
                )
                .replacen("%1$s", &update_core(), 1)
                .replacen("%2$s", &update_php(), 1),
            );
            message.push_str(&annotation());
        } else if can("update_core") {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Please update WordPress</a>."#, None)
                    .replacen("%s", &update_core(), 1),
            );
        } else if can("update_php") {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Learn more about updating PHP</a>."#, None)
                    .replacen("%s", &update_php(), 1),
            );
            message.push_str(&annotation());
        }
    } else if !wp {
        message = h.translate(
            "This theme does not work with your version of WordPress.",
            None,
        );
        if can("update_core") {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Please update WordPress</a>."#, None)
                    .replacen("%s", &update_core(), 1),
            );
        }
    } else {
        message = h.translate("This theme does not work with your version of PHP.", None);
        if can("update_php") {
            message.push(' ');
            message.push_str(
                &h.translate(r#"<a href="%s">Learn more about updating PHP</a>."#, None)
                    .replacen("%s", &update_php(), 1),
            );
            message.push_str(&annotation());
        }
    }
    h.kses(&message, &INLINE_MARKUP)
}

/// `(string) ( $theme->$name ?? '' )`.
fn text(theme: &Value, name: &str) -> String {
    theme.get(name).and_then(scalar_string).unwrap_or_default()
}

/// `_wp_admin_list_table_text()`: tags stripped, character references decoded.
pub(crate) fn list_table_text(h: &dyn ExtensionHelpers, html: &str) -> String {
    h.html_entity_decode(&h.strip_all_tags(html))
}

/// The stars, 0 to 5 in halves: `round( (float) str_replace( ',', '.', (string) $rating ) / 10, 0 ) / 2`.
fn rating_value(theme: &Value) -> f64 {
    let rating = theme
        .get("rating")
        .and_then(scalar_string)
        .unwrap_or_else(|| "0".into())
        .replace(',', ".");
    (crate::value::float_of(&rating) / 10.0).round() / 2.0
}

/// `_wp_admin_theme_directory_url()`: an address when it is http(s) (a protocol-relative one in this request's
/// scheme), else `None`.
fn directory_url(h: &dyn ExtensionHelpers, url: &str) -> Option<String> {
    let url = if url.starts_with("//") {
        h.set_url_scheme(url)
    } else {
        url.to_owned()
    };
    let safe = h.esc_url_raw(&url, &["http", "https"]);
    let lower = safe
        .get(..8)
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let rest = if lower.starts_with("https://") {
        &safe[8..]
    } else if lower.starts_with("http://") {
        &safe[7..]
    } else {
        return None;
    };
    (!rest.is_empty() && !rest.starts_with('/')).then_some(safe)
}

/// `_wp_admin_theme_directory_preview_url()`: the preview address when it is http(s) on a host that is neither the
/// admin's, the front end's nor the site's (in any scheme), else `None`, so the page never frames this site.
fn preview_url(h: &dyn ExtensionHelpers, url: &str) -> Option<String> {
    let safe = directory_url(h, url)?;
    let own = [h.admin_url(), h.home_url(), h.site_url()].map(|url| origin(&url));
    (!own.contains(&origin(&safe))).then_some(safe)
}

/// `strtolower( host ) . ':' . port` of `wp_parse_url( $address )`, or `""` when it has no host.
fn origin(address: &str) -> String {
    let rest = match address.split_once(':') {
        Some((scheme, rest))
            if !scheme.is_empty()
                && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            rest
        }
        _ => address,
    };
    let Some(rest) = rest.strip_prefix("//") else {
        return String::new();
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let (host, port) = if host_port.starts_with('[') {
        match host_port.split_once(']') {
            Some((host, rest)) => (format!("{host}]"), rest.strip_prefix(':').unwrap_or("")),
            None => (host_port.to_owned(), ""),
        }
    } else {
        match host_port.rsplit_once(':') {
            Some((host, port)) => (host.to_owned(), port),
            None => (host_port.to_owned(), ""),
        }
    };
    if host.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return String::new();
    }
    format!("{}:{port}", host.to_ascii_lowercase())
}

/// `set_url_scheme( $url, 'relative' )`: the address without its scheme and host, `/` when nothing is left.
pub(crate) fn relative_url(url: &str) -> String {
    let rest = match url.split_once("://") {
        Some((scheme, rest))
            if !scheme.is_empty()
                && scheme
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_') =>
        {
            rest.find('/').map_or("", |at| &rest[at..])
        }
        _ => url,
    };
    let rest = rest.trim_start();
    if rest.is_empty() {
        "/".into()
    } else {
        rest.to_owned()
    }
}

/// `add_query_arg( array( $key => $value ), $url )` for an address without `key`: the argument appended, before a
/// fragment.
pub(crate) fn add_query_arg(url: &str, key: &str, value: &str) -> String {
    let (base, fragment) = match url.split_once('#') {
        Some((base, fragment)) => (base, format!("#{fragment}")),
        None => (url, String::new()),
    };
    let separator = if base.contains('?') { "&" } else { "?" };
    format!("{base}{separator}{key}={value}{fragment}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origins_as_wp_parse_url_reads_them() {
        assert_eq!(origin("https://Site.TEST/wp-admin/"), "site.test:");
        assert_eq!(origin("http://site.test:8080"), "site.test:8080");
        assert_eq!(origin("//u:p@cdn.test/x"), "cdn.test:");
        assert_eq!(origin("https://[::1]:8443/"), "[::1]:8443");
        assert_eq!(origin("/relative"), "");
    }

    #[test]
    fn relative_urls() {
        assert_eq!(
            relative_url("https://site.test/wp-admin/theme-install.php"),
            "/wp-admin/theme-install.php"
        );
        assert_eq!(relative_url("https://site.test"), "/");
    }

    #[test]
    fn query_args_are_appended() {
        assert_eq!(add_query_arg("a.php", "k", "v"), "a.php?k=v");
        assert_eq!(add_query_arg("a.php?x=1#f", "k", "v"), "a.php?x=1&k=v#f");
    }
}
