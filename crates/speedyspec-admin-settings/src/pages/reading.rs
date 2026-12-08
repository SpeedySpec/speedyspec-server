//! `settings/reading` (Strategy): the reference's `WP_REST_Admin_Reading_Settings_Controller` over
//! `wp-includes/admin/settings-reading.php` (`wp_admin_get_reading_settings()` and its helpers).
//!
//! A read first fixes `show_on_front` as the classic screen does when it is shown (a write on a read, as the reference
//! does it). The pages it reads through the optional `posts` area: unbound, nothing is written, the page selectors
//! have no choices and keep their stored values, and `posts` is listed in `unavailable`. The warnings are computed
//! from the options the reference reads (`wp_page_for_privacy_policy` included), not through the privacy area.

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::SettingsError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_empty;

use super::{helpers_ok, label, option, php_int, text, unavailable_area, with_unavailable};
use crate::save::checked;
use crate::{
    ArgKind, ArgSchema, SettingsPage, SettingsPorts, SubmittedValues, capture_settings_sections,
    save_settings_page, shown_choice,
};

/// The Reading Settings screen.
#[derive(Default)]
pub struct ReadingSettings;

/// `wp_admin_reading_settings_all_fields()`, in screen order.
const ALL_FIELDS: [&str; 8] = [
    "show_on_front",
    "page_on_front",
    "page_for_posts",
    "posts_per_page",
    "posts_per_rss",
    "rss_use_excerpt",
    "blog_public",
    "blog_charset",
];

/// `wp_admin_reading_settings_checkbox_values()`: "Discourage search engines" posts `0` when checked and nothing when
/// unchecked (saved as `1`).
const CHECKBOXES: [(&str, &str, Option<&str>); 1] = [("blog_public", "0", None)];

/// `wp_admin_reading_settings_table_sections()`.
const TABLE_SECTIONS: [&str; 1] = ["default"];

/// `wp_admin_reading_settings_actions()`: the action whose callbacks turn the checkbox into radio buttons.
const PRIVACY_SELECTOR: &str = "blog_privacy_selector";

/// The page selectors and the choices each shows.
const PAGE_SELECTORS: [(&str, &str); 2] = [
    ("page_on_front", "pageOnFront"),
    ("page_for_posts", "pageForPosts"),
];

/// The statuses of the pages `get_pages()` lists by default (the classic selectors pass none).
const PAGE_STATUSES: [&str; 1] = ["publish"];

const fn number(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::Integer, description)
}

/// `get_value_properties()`.
const VALUE_PROPERTIES: [(&str, ArgSchema); 8] = [
    (
        "show_on_front",
        ArgSchema {
            enum_values: Some(&["posts", "page"]),
            ..ArgSchema::of(
                ArgKind::String,
                "What the homepage displays: the latest posts, or a static page.",
            )
        },
    ),
    (
        "page_on_front",
        number(
            "ID of the page shown as the homepage, 0 for none. Saved as 0 while the homepage displays the latest posts.",
        ),
    ),
    (
        "page_for_posts",
        number(
            "ID of the page that shows the latest posts, 0 for none. Saved as 0 while the homepage displays the latest posts.",
        ),
    ),
    (
        "posts_per_page",
        number("Number of recent posts shown on archive pages."),
    ),
    (
        "posts_per_rss",
        number("Number of recent items shown in syndication feeds."),
    ),
    (
        "rss_use_excerpt",
        ArgSchema {
            enum_values: Some(&["0", "1"]),
            ..ArgSchema::of(
                ArgKind::String,
                "Whether each post in a feed includes its full text (0) or an excerpt (1).",
            )
        },
    ),
    (
        "blog_public",
        ArgSchema::of(
            ArgKind::StringIntegerOrBoolean,
            "Search engine visibility: true to discourage search engines from indexing the site (saved as 0), false to allow them (saved as 1), or the value of a visibility radio button (false for none checked, saved as 1).",
        ),
    ),
    (
        "blog_charset",
        ArgSchema::of(
            ArgKind::String,
            "Encoding for pages and feeds. Only when the site does not use UTF-8.",
        ),
    ),
];

impl SettingsPage for ReadingSettings {
    fn page(&self) -> &'static str {
        "reading"
    }

    /// `wp_admin_reading_settings_fields()`.
    fn fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        fields(p)
    }

    /// The encoding field on a UTF-8 site: a save that gives it is refused.
    fn unavailable_fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        let fields = fields(p)?;
        Ok(ALL_FIELDS
            .into_iter()
            .filter(|field| !fields.contains(field))
            .collect())
    }

    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        &CHECKBOXES
    }

    fn value_properties(&self) -> &'static [(&'static str, ArgSchema)] {
        &VALUE_PROPERTIES
    }

    fn settings(
        &self,
        p: &SettingsPorts,
        user: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        reading_settings(self, p, user)
    }

    /// `wp_admin_save_settings_page( 'reading', $this->get_fields(), _wp_admin_reading_settings_values_to_save(
    /// $values ), … )`, in that order.
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        let fields = fields(p)?;
        let values = values_to_save(p, values)?;
        save_settings_page(p, self.page(), &fields, values, self.checkbox_values())
    }
}

/// `wp_admin_reading_settings_fields()`: the encoding field only when the site's character set is not UTF-8
/// (`is_utf8_charset()` reads `blog_charset`, whose filters may fail).
fn fields(p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
    let utf8 = p.helpers.is_utf8_charset();
    helpers_ok(p)?;
    Ok(ALL_FIELDS
        .into_iter()
        .filter(|field| !(utf8 && *field == "blog_charset"))
        .collect())
}

/// Whether `value` is the string `text` (PHP's `===` with a string).
fn is(value: &HookValue, text: &str) -> bool {
    matches!(&*value.read(), HookValue::Str(s) if s == text)
}

/// `_wp_admin_reading_settings_values_to_save()`: while the homepage displays the latest posts (as given, or as stored
/// when `show_on_front` is not given), both page selectors post nothing, as the classic form's disabled selectors.
fn values_to_save(
    p: &SettingsPorts,
    mut values: SubmittedValues,
) -> Result<SubmittedValues, AdminError> {
    let given = values
        .values
        .iter()
        .find(|(name, _)| name == "show_on_front")
        .map(|(_, value)| value.clone());
    let static_page = match given {
        Some(value) => value == Value::from("page"),
        None => is(&option(p, "show_on_front")?, "page"),
    };
    if !static_page {
        for (field, _) in PAGE_SELECTORS {
            match values.values.iter_mut().find(|(name, _)| name == field) {
                Some((_, value)) => *value = Value::Null,
                None => values.values.push((field.to_owned(), Value::Null)),
            }
        }
    }
    Ok(values)
}

/// `_wp_admin_reading_settings_fix_show_on_front()`: `show_on_front` set to `posts` when the site has no pages, or when
/// it is `page` without a homepage or a posts page; whether the site has pages. A failure of a plugin's option filter
/// (the write's included) is the read's. With the `posts` area unbound nothing is read or written: no pages.
fn fix_show_on_front(
    p: &SettingsPorts,
    unavailable: &mut Vec<&'static str>,
) -> Result<bool, AdminError> {
    let Some(pages) = &p.pages else {
        unavailable_area(unavailable, "posts");
        return Ok(false);
    };
    let posts = || {
        checked(
            p,
            p.shell.options.update_option(
                "show_on_front",
                HookValue::Str("posts".into()),
                HookValue::Null,
            ),
        )
        .map(drop)
    };
    if !checked(p, pages.has_pages())? {
        if !is(&option(p, "show_on_front")?, "posts") {
            posts()?;
        }
        return Ok(false);
    }
    if is(&option(p, "show_on_front")?, "page")
        && php_empty(&option(p, "page_on_front")?)
        && php_empty(&option(p, "page_for_posts")?)
    {
        posts()?;
    }
    Ok(true)
}

/// `wp_admin_reading_settings_pages( $name )`: the classic selector's pages (its `selected` read first, as its
/// arguments read it), each `{value, label, depth}`, the label (after `list_pages`, which the port applies) as text.
fn page_choices(p: &SettingsPorts, name: &str) -> Result<Vec<Value>, AdminError> {
    option(p, name)?;
    let Some(pages) = &p.pages else {
        return Ok(Vec::new());
    };
    Ok(checked(p, pages.dropdown(&PAGE_STATUSES))?
        .into_iter()
        .map(|page| {
            Value::map([
                ("value", Value::Int(page.value as i64)),
                ("label", Value::String(label(p, &page.label))),
                ("depth", Value::Int(i64::from(page.depth))),
            ])
        })
        .collect())
}

/// `_wp_admin_reading_settings_radio_values( $html )`: `1` and `0`, then the value of each radio button named
/// `blog_public` in the action's output, in document order (`on` without a value, empty for a bare `value`).
fn radio_values(p: &SettingsPorts, html: &str) -> Vec<String> {
    let mut values = vec!["1".to_owned(), "0".to_owned()];
    for tag in p.helpers.html_tag_attributes(html, "INPUT") {
        let attribute = |name: &str| tag.iter().find(|(n, _)| n == name).map(|(_, v)| v);
        let radio =
            matches!(attribute("type"), Some(Some(kind)) if kind.eq_ignore_ascii_case("radio"));
        let named = matches!(attribute("name"), Some(Some(name)) if name == "blog_public");
        if !radio || !named {
            continue;
        }
        let value = match attribute("value") {
            None => "on",
            Some(None) => "",
            Some(Some(value)) => value.as_str(),
        };
        if !values.iter().any(|v| v == value) {
            values.push(value.to_owned());
        }
    }
    values
}

/// `wp_admin_reading_settings_warnings( $has_pages )`, from the saved options compared as text.
fn warnings(p: &SettingsPorts, has_pages: bool) -> Result<Value, AdminError> {
    let on_front = text(&option(p, "page_on_front")?);
    let for_posts = text(&option(p, "page_for_posts")?);
    let privacy = option(p, "wp_page_for_privacy_policy")?;
    let front_page = has_pages && is(&option(p, "show_on_front")?, "page") && for_posts == on_front;
    let privacy_policy = has_pages
        && !php_empty(&privacy)
        && (text(&privacy) == for_posts || text(&privacy) == on_front);
    Ok(Value::map([
        ("frontPage", Value::Bool(front_page)),
        ("privacyPolicy", Value::Bool(privacy_policy)),
    ]))
}

/// `wp_admin_get_reading_settings()`.
fn reading_settings(
    page: &ReadingSettings,
    p: &SettingsPorts,
    user: Option<u64>,
) -> Result<IndexMap<String, Value>, AdminError> {
    // `_wp_admin_settings_page_load()`: the menu, which fires `admin_init` once per request.
    p.shell.menu.entries(user)?;
    let mut unavailable = Vec::new();

    let has_pages = fix_show_on_front(p, &mut unavailable)?;
    let fields = fields(p)?;

    let mut choices: IndexMap<&str, Vec<Value>> = IndexMap::new();
    for (field, list) in PAGE_SELECTORS {
        let pages = if has_pages {
            page_choices(p, field)?
        } else {
            Vec::new()
        };
        choices.insert(list, pages);
    }

    let (legacy, areas) =
        capture_settings_sections(p, page.page(), &TABLE_SECTIONS, &[PRIVACY_SELECTOR]);
    for area in areas {
        unavailable_area(&mut unavailable, area);
    }
    let action = legacy
        .actions
        .as_ref()
        .and_then(|actions| actions.get(PRIVACY_SELECTOR));
    let privacy_selector = action.and_then(|a| a.get("hooked")) == Some(&Value::Bool(true));
    let html = match action.and_then(|a| a.get("html")) {
        Some(Value::String(html)) => html.as_str(),
        _ => "",
    };
    let radio_values = radio_values(p, html);

    // `_wp_admin_reading_settings_shown_values()`.
    let mut values: IndexMap<&str, Value> = IndexMap::new();
    let mut unshown: Vec<&str> = Vec::new();
    for name in ALL_FIELDS {
        let stored = option(p, name)?;
        let value = match name {
            "page_on_front" | "page_for_posts" | "posts_per_page" | "posts_per_rss" => {
                Value::Int(php_int(&stored))
            }
            _ => Value::String(text(&stored)),
        };
        values.insert(name, value);
    }
    for (field, list) in PAGE_SELECTORS {
        let pages = &choices[list];
        if pages.is_empty() {
            continue;
        }
        // Over a page that is not a choice the selector shows "— Select —" (0), its first option.
        let mut options = vec![Value::map([("value", Value::Int(0))])];
        options.extend(pages.iter().cloned());
        let shown = shown_choice(&values[field], &options, None);
        values.insert(field, shown.value);
        if shown.unshown {
            unshown.push(field);
        }
    }
    let stored = match &values["blog_public"] {
        Value::String(stored) => stored.clone(),
        _ => String::new(),
    };
    let blog_public = if privacy_selector {
        if radio_values.contains(&stored) {
            Value::String(stored)
        } else {
            unshown.push("blog_public");
            Value::Bool(false)
        }
    } else {
        if stored != "0" && stored != "1" {
            unshown.push("blog_public");
        }
        Value::Bool(stored == "0")
    };
    values.insert("blog_public", blog_public);

    let mut data: IndexMap<String, Value> = values
        .into_iter()
        .filter(|(name, _)| fields.contains(name))
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    let unshown = unshown
        .into_iter()
        .filter(|field| fields.contains(field))
        .map(Value::from)
        .collect();
    data.insert("unshown".into(), Value::List(unshown));
    let choices = choices
        .into_iter()
        .map(|(list, pages)| (list.to_owned(), Value::List(pages)))
        .collect();
    data.insert("choices".into(), Value::Map(choices));
    data.insert(
        "flags".into(),
        Value::map([
            ("pages", Value::Bool(has_pages)),
            ("privacySelector", Value::Bool(privacy_selector)),
            ("blogCharset", Value::Bool(fields.contains(&"blog_charset"))),
        ]),
    );
    data.insert("warnings".into(), warnings(p, has_pages)?);
    data.insert("locked".into(), Value::List(Vec::new()));
    data.insert("multisite".into(), Value::Bool(p.shell.multisite));
    data.insert("legacySections".into(), legacy.to_value());
    Ok(with_unavailable(data, &unavailable))
}
