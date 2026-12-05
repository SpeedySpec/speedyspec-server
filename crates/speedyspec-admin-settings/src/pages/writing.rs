//! `settings/writing` (Strategy): the reference's `WP_REST_Admin_Writing_Settings_Controller` over
//! `wp-includes/admin/settings-writing.php` (`wp_admin_get_writing_settings()` and its helpers).
//!
//! The screen's parts follow five conditions ([`WritingFlags`]), two of them filters: they are computed once per call,
//! for a read and for a save (whose fresh body is a read of its own). The category selectors read through the
//! optional `taxonomy` area and the post formats through the optional `posts` area: an unbound one leaves its choices
//! empty, its select's stored value as it is, and is listed in `unavailable`.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::Restore;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::SettingsError;
use speedyspec_admin_shell::errors::failed;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_empty;

use super::{
    helpers_ok, option, php_int, php_less_than, text, truthy, unavailable_area, with_unavailable,
};
use crate::save::checked;
use crate::{
    ArgKind, ArgSchema, SettingsPage, SettingsPorts, SubmittedValues, capture_settings_sections,
    save_settings_page, shown_choice, unshown_checkboxes,
};

/// The Writing Settings screen. While a save runs it keeps the conditions of the screen's parts, computed once for the
/// save (the reference's `$flags` property).
#[derive(Default)]
pub struct WritingSettings {
    saving: Rc<RefCell<Option<WritingFlags>>>,
}

/// `wp_admin_writing_settings_flags()`: the conditions under which the screen shows its parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct WritingFlags {
    /// The Formatting checkboxes: sites installed before WordPress 4.3.
    formatting: bool,
    /// The Default Link Category selector: the Link Manager is enabled.
    link_manager: bool,
    /// The Post via email section (`enable_post_by_email_configuration`).
    post_by_email: bool,
    /// The Update Services section (`enable_update_services_configuration`).
    update_services: bool,
    /// The site asks search engines to index it.
    blog_public: bool,
}

impl WritingFlags {
    /// `{formatting, linkManager, postByEmail, updateServices, blogPublic}`.
    fn to_value(self) -> Value {
        Value::map([
            ("formatting", Value::Bool(self.formatting)),
            ("linkManager", Value::Bool(self.link_manager)),
            ("postByEmail", Value::Bool(self.post_by_email)),
            ("updateServices", Value::Bool(self.update_services)),
            ("blogPublic", Value::Bool(self.blog_public)),
        ])
    }
}

/// `wp_admin_writing_settings_all_fields()`, in screen order.
const ALL_FIELDS: [&str; 11] = [
    "use_smilies",
    "use_balanceTags",
    "default_category",
    "default_post_format",
    "default_link_category",
    "mailserver_url",
    "mailserver_port",
    "mailserver_login",
    "mailserver_pass",
    "default_email_category",
    "ping_sites",
];

const FORMATTING_FIELDS: [&str; 2] = ["use_smilies", "use_balanceTags"];

const MAIL_FIELDS: [&str; 5] = [
    "mailserver_url",
    "mailserver_port",
    "mailserver_login",
    "mailserver_pass",
    "default_email_category",
];

/// `wp_admin_writing_settings_checkbox_values()`: both post `1`, and nothing when unchecked.
const CHECKBOXES: [(&str, &str, Option<&str>); 2] =
    [("use_smilies", "1", None), ("use_balanceTags", "1", None)];

/// The selects and the choices each shows.
const SELECTS: [(&str, &str); 4] = [
    ("default_category", "categories"),
    ("default_post_format", "postFormats"),
    ("default_link_category", "linkCategories"),
    ("default_email_category", "categories"),
];

/// The values of the Default Post Format selector: `0` for the standard format, then the slugs of
/// `get_post_format_strings()` (fixed by WordPress, not filtered).
const POST_FORMAT_VALUES: [&str; 10] = [
    "0", "aside", "chat", "gallery", "link", "image", "quote", "status", "video", "audio",
];

const fn checkbox(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::Boolean, description)
}

const fn category(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::Integer, description)
}

const fn string(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::String, description)
}

/// `get_value_properties()`.
const VALUE_PROPERTIES: [(&str, ArgSchema); 11] = [
    (
        "use_smilies",
        checkbox(
            "Whether emoticons are converted to graphics on display. Only on sites installed before WordPress 4.3.",
        ),
    ),
    (
        "use_balanceTags",
        checkbox(
            "Whether invalidly nested XHTML is corrected automatically. Only on sites installed before WordPress 4.3.",
        ),
    ),
    (
        "default_category",
        category("ID of the default post category."),
    ),
    (
        "default_post_format",
        ArgSchema {
            enum_values: Some(&POST_FORMAT_VALUES),
            ..string("Default post format, 0 for the standard format.")
        },
    ),
    (
        "default_link_category",
        category("ID of the default link category. Only while the Link Manager is enabled."),
    ),
    (
        "mailserver_url",
        string("Mail server for posting by email. Only when post by email is enabled."),
    ),
    (
        "mailserver_port",
        ArgSchema::of(
            ArgKind::StringOrInteger,
            "Port of the mail server. Only when post by email is enabled.",
        ),
    ),
    (
        "mailserver_login",
        string("Login name of the mail account. Only when post by email is enabled."),
    ),
    (
        "mailserver_pass",
        string("Password of the mail account. Only when post by email is enabled."),
    ),
    (
        "default_email_category",
        category(
            "ID of the default category of posts by email. Only when post by email is enabled.",
        ),
    ),
    (
        "ping_sites",
        string(
            "Update services to notify, one URL per line. Only on a single public site with update services enabled.",
        ),
    ),
];

/// Ends a save's conditions when dropped (Memento: the reference's `finally`).
struct SaveFlags(Rc<RefCell<Option<WritingFlags>>>);

impl Drop for SaveFlags {
    fn drop(&mut self) {
        self.0.borrow_mut().take();
    }
}

impl Restore for SaveFlags {}

impl SettingsPage for WritingSettings {
    fn page(&self) -> &'static str {
        "writing"
    }

    /// `wp_admin_writing_settings_fields( $this->flags )`: the save's conditions while a save runs. Outside a save
    /// they are computed here, and a plugin failure in their filters hides the parts (a read computes them itself
    /// and answers the failure).
    fn fields(&self, p: &SettingsPorts) -> Vec<&'static str> {
        let flags = match *self.saving.borrow() {
            Some(flags) => flags,
            None => flags(p).unwrap_or_default(),
        };
        fields(p, flags)
    }

    /// The fields of the parts the site does not show: a save that gives one is refused.
    fn unavailable_fields(&self, p: &SettingsPorts) -> Vec<&'static str> {
        let fields = self.fields(p);
        ALL_FIELDS
            .into_iter()
            .filter(|field| !fields.contains(field))
            .collect()
    }

    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        &CHECKBOXES
    }

    fn value_properties(&self) -> &'static [(&'static str, ArgSchema)] {
        &VALUE_PROPERTIES
    }

    /// `update_item()`'s `$this->flags = wp_admin_writing_settings_flags()`: once for the checks and the save.
    fn begin_save(&self, p: &SettingsPorts) -> Result<Option<Box<dyn Restore>>, AdminError> {
        *self.saving.borrow_mut() = Some(flags(p)?);
        Ok(Some(Box::new(SaveFlags(self.saving.clone()))))
    }

    /// `wp_admin_get_writing_settings()`, which computes its own conditions (a save's fresh body included).
    fn settings(
        &self,
        p: &SettingsPorts,
        user: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        writing_settings(self, p, user)
    }

    /// `wp_admin_save_settings_page( 'writing', wp_admin_writing_settings_fields( $this->flags ), … )`.
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        save_settings_page(
            p,
            self.page(),
            &self.fields(p),
            values,
            self.checkbox_values(),
        )
    }
}

/// `wp_admin_writing_settings_flags()`: each plugin failure answered as it failed, before anything else runs.
fn flags(p: &SettingsPorts) -> Result<WritingFlags, AdminError> {
    let initial_db_version = p.helpers.get_site_option("initial_db_version");
    helpers_ok(p)?;
    let formatting = php_less_than(&initial_db_version, 32453);
    let link_manager = !php_empty(&option(p, "link_manager_enabled")?);
    let filter = |hook: &str| -> Result<bool, AdminError> {
        p.shell
            .hooks
            .apply_filters(hook, &[Value::Bool(true)])
            .map(|answer| truthy(&answer))
            .map_err(|failure| failed(&p.shell, failure))
    };
    let post_by_email = filter("enable_post_by_email_configuration")?;
    let update_services = filter("enable_update_services_configuration")?;
    // As the classic screen and the allowed options list compare it.
    let blog_public = matches!(&*option(p, "blog_public")?.read(), HookValue::Str(v) if v == "1");
    Ok(WritingFlags {
        formatting,
        link_manager,
        post_by_email,
        update_services,
        blog_public,
    })
}

/// `wp_admin_writing_settings_fields( $flags )`: `ping_sites` only on a single public site with the section.
fn fields(p: &SettingsPorts, flags: WritingFlags) -> Vec<&'static str> {
    ALL_FIELDS
        .into_iter()
        .filter(|field| {
            if FORMATTING_FIELDS.contains(field) {
                flags.formatting
            } else if MAIL_FIELDS.contains(field) {
                flags.post_by_email
            } else if *field == "default_link_category" {
                flags.link_manager
            } else if *field == "ping_sites" {
                flags.update_services && flags.blog_public && !p.shell.multisite
            } else {
                true
            }
        })
        .collect()
}

/// `wp_admin_writing_settings_table_sections( $flags )`: the mail table only with post by email.
fn table_sections(flags: WritingFlags) -> &'static [&'static str] {
    if flags.post_by_email {
        &["default", "remote_publishing", "post_via_email"]
    } else {
        &["default", "remote_publishing"]
    }
}

/// `wp_admin_get_writing_settings()`.
fn writing_settings(
    page: &WritingSettings,
    p: &SettingsPorts,
    user: Option<u64>,
) -> Result<IndexMap<String, Value>, AdminError> {
    // `_wp_admin_settings_page_load()`: the menu, which fires `admin_init` once per request.
    p.shell.menu.entries(user)?;
    let mut unavailable = Vec::new();

    // Computed once: the parts' filters run once per call.
    let flags = flags(p)?;
    let fields = fields(p, flags);

    // Each list, or `None` when its area is unbound (its select then keeps its stored value).
    let mut lists: IndexMap<&str, Option<Vec<Value>>> = IndexMap::new();
    lists.insert("categories", categories(p, "category", &mut unavailable)?);
    lists.insert("postFormats", post_formats(p, &mut unavailable)?);
    if flags.link_manager {
        lists.insert(
            "linkCategories",
            categories(p, "link_category", &mut unavailable)?,
        );
    }

    let mut values: IndexMap<&str, Value> = IndexMap::new();
    for name in ALL_FIELDS {
        let stored = option(p, name)?;
        let value = match name {
            "use_smilies" | "use_balanceTags" => Value::Bool(text(&stored) == "1"),
            "default_category" | "default_link_category" | "default_email_category" => {
                Value::Int(php_int(&stored))
            }
            _ => Value::String(text(&stored)),
        };
        values.insert(name, value);
    }

    let checkboxes: Vec<&str> = CHECKBOXES.iter().map(|(name, _, _)| *name).collect();
    let mut unshown = unshown_checkboxes(p, &checkboxes, &fields);
    for (field, list) in SELECTS {
        let Some(Some(choices)) = lists.get(list) else {
            continue;
        };
        if !fields.contains(&field) {
            continue;
        }
        // A select without options posts nothing, which is saved as 0 (or empty for the format).
        let nothing = if list == "postFormats" {
            Value::from("")
        } else {
            Value::Int(0)
        };
        let shown = shown_choice(&values[field], choices, Some(nothing));
        values.insert(field, shown.value);
        if shown.unshown {
            unshown.push(field.to_owned());
        }
    }

    let mut data: IndexMap<String, Value> = values
        .into_iter()
        .filter(|(name, _)| fields.contains(name))
        .map(|(name, value)| (name.to_owned(), value))
        .collect();
    // In screen order.
    let unshown = fields
        .iter()
        .filter(|field| unshown.iter().any(|u| u == *field))
        .map(|field| Value::from(*field))
        .collect();
    data.insert("unshown".into(), Value::List(unshown));
    let choices = lists
        .into_iter()
        .map(|(list, choices)| (list.to_owned(), Value::List(choices.unwrap_or_default())))
        .collect();
    data.insert("choices".into(), Value::Map(choices));
    data.insert("flags".into(), flags.to_value());
    data.insert(
        "randomStrings".into(),
        Value::List(random_strings(p, flags.post_by_email)?),
    );
    data.insert("locked".into(), Value::List(Vec::new()));
    data.insert("multisite".into(), Value::Bool(p.shell.multisite));
    let (sections, areas) = capture_settings_sections(p, page.page(), table_sections(flags), &[]);
    data.insert("legacySections".into(), sections.to_value());
    unavailable.extend(areas);
    Ok(with_unavailable(data, &unavailable))
}

/// `wp_admin_writing_settings_categories( $taxonomy )`: each term of the classic selector, `{value, label, depth}`
/// (the port applies `list_cats`); `None` with the `taxonomy` area unbound.
fn categories(
    p: &SettingsPorts,
    taxonomy: &str,
    unavailable: &mut Vec<&'static str>,
) -> Result<Option<Vec<Value>>, AdminError> {
    let Some(terms) = &p.terms else {
        unavailable_area(unavailable, "taxonomy");
        return Ok(None);
    };
    let choices = checked(p, terms.dropdown(taxonomy))?
        .into_iter()
        .map(|term| {
            Value::map([
                ("value", Value::Int(term.value as i64)),
                ("label", Value::String(term.label)),
                ("depth", Value::Int(i64::from(term.depth))),
            ])
        })
        .collect();
    Ok(Some(choices))
}

/// `wp_admin_writing_settings_post_formats()`: `0` for the standard format, then the others; `None` with the `posts`
/// area unbound.
fn post_formats(
    p: &SettingsPorts,
    unavailable: &mut Vec<&'static str>,
) -> Result<Option<Vec<Value>>, AdminError> {
    let Some(formats) = &p.formats else {
        unavailable_area(unavailable, "posts");
        return Ok(None);
    };
    let strings = formats.strings();
    helpers_ok(p)?;
    let choice = |value: &str, label: &str| {
        Value::map([("value", Value::from(value)), ("label", Value::from(label))])
    };
    let standard = strings
        .iter()
        .find(|(slug, _)| slug == "standard")
        .map_or("", |(_, label)| label.as_str());
    let mut choices = vec![choice("0", standard)];
    choices.extend(
        strings
            .iter()
            .filter(|(slug, _)| slug != "standard")
            .map(|(slug, label)| choice(slug, label)),
    );
    Ok(Some(choices))
}

/// `wp_admin_writing_settings_random_strings( $post_by_email )`: three `wp_generate_password( 8, false )`, none
/// without post by email. A dying `random_password` filter stops the read where it died.
fn random_strings(p: &SettingsPorts, post_by_email: bool) -> Result<Vec<Value>, AdminError> {
    if !post_by_email {
        return Ok(Vec::new());
    }
    let mut strings = Vec::with_capacity(3);
    for _ in 0..3 {
        let generated = p.helpers.wp_generate_password(8, false);
        helpers_ok(p)?;
        strings.push(Value::String(generated));
    }
    Ok(strings)
}
