//! `settings/discussion` (Strategy): the reference's `WP_REST_Admin_Discussion_Settings_Controller` over
//! `wp-includes/admin/settings-discussion.php` (`wp_admin_get_discussion_settings()` and its helpers).
//!
//! Every site has the 25 fields. The default avatars' images read through the optional `avatars` area (and the
//! current user's email through the `users` area): unbound, each image URL is empty, the classic avatar list is not
//! printed (`avatarHtml` null), and the area is listed in `unavailable`. The `avatar_defaults` filter still names the
//! choices.

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::failed;
use speedyspec_admin_shell::{SettingsError, ShellFailure};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_empty;
use speedyspec_wp_users_contracts::UserField;

use super::{helpers_ok, label, option, php_int, text, unavailable_area, with_unavailable};
use crate::legacy_args::{ArgPattern, hook_value, numeric, php_text};
use crate::save::checked;
use crate::{
    ActionPrinter, ArgKind, ArgSchema, SettingsPage, SettingsPorts, SubmittedValues,
    capture_settings_sections, save_settings_page,
};

/// The Discussion Settings screen.
#[derive(Default)]
pub struct DiscussionSettings;

/// `wp_admin_discussion_settings_fields()`, in screen order; the same on a single site and on a network.
const FIELDS: [&str; 25] = [
    "default_pingback_flag",
    "default_ping_status",
    "default_comment_status",
    "require_name_email",
    "comment_registration",
    "close_comments_for_old_posts",
    "close_comments_days_old",
    "show_comments_cookies_opt_in",
    "thread_comments",
    "thread_comments_depth",
    "page_comments",
    "comments_per_page",
    "default_comments_page",
    "comment_order",
    "comments_notify",
    "moderation_notify",
    "wp_notes_notify",
    "comment_moderation",
    "comment_previously_approved",
    "comment_max_links",
    "moderation_keys",
    "disallowed_keys",
    "show_avatars",
    "avatar_rating",
    "avatar_default",
];

/// `wp_admin_discussion_settings_checkbox_values()`: the two statuses post `open`, the others `1`; all post nothing
/// when unchecked.
const CHECKBOXES: [(&str, &str, Option<&str>); 15] = [
    ("default_pingback_flag", "1", None),
    ("default_ping_status", "open", None),
    ("default_comment_status", "open", None),
    ("require_name_email", "1", None),
    ("comment_registration", "1", None),
    ("close_comments_for_old_posts", "1", None),
    ("show_comments_cookies_opt_in", "1", None),
    ("thread_comments", "1", None),
    ("page_comments", "1", None),
    ("comments_notify", "1", None),
    ("moderation_notify", "1", None),
    ("wp_notes_notify", "1", None),
    ("comment_moderation", "1", None),
    ("comment_previously_approved", "1", None),
    ("show_avatars", "1", None),
];

/// `_wp_admin_discussion_settings_number_fields()`.
const NUMBER_FIELDS: [&str; 3] = [
    "close_comments_days_old",
    "comments_per_page",
    "comment_max_links",
];

/// `_wp_admin_discussion_settings_radio_fields()` and the thread depth: an empty value posts nothing.
const EMPTY_POSTS_NOTHING: [&str; 3] = ["avatar_rating", "avatar_default", "thread_comments_depth"];

/// `wp_admin_discussion_settings_table_sections()`.
const TABLE_SECTIONS: [&str; 2] = ["default", "avatars"];

/// `_wp_admin_discussion_settings_avatar_action()`: the private action that prints the classic avatar list.
const AVATAR_LIST: &str = "_wp_admin_discussion_avatar_list";

/// The reference's callback on [`AVATAR_LIST`], by name: `remove_action()` and `has_action()` find it under it.
const PRINT_AVATAR_LIST: &str = "_wp_admin_discussion_settings_print_avatar_list";

/// The "Maximum Rating" radio buttons: each rating and its untranslated description.
const RATINGS: [(&str, &str); 4] = [
    ("G", "G &#8212; Suitable for all audiences"),
    (
        "PG",
        "PG &#8212; Possibly offensive, usually for audiences 13 and above",
    ),
    ("R", "R &#8212; Intended for adult audiences above 17"),
    ("X", "X &#8212; Even more mature than above"),
];

/// The default avatars before the `avatar_defaults` filter: each option value and its untranslated name.
const AVATAR_DEFAULTS: [(&str, &str); 10] = [
    ("mystery", "Mystery Person"),
    ("blank", "Blank"),
    ("gravatar_default", "Gravatar Logo"),
    ("identicon", "Identicon (Generated)"),
    ("wavatar", "Wavatar (Generated)"),
    ("monsterid", "MonsterID (Generated)"),
    ("retro", "Retro (Generated)"),
    ("robohash", "RoboHash (Generated)"),
    ("initials", "Initials (Generated)"),
    ("color", "Color (Generated)"),
];

/// The image size of the avatar choices.
const AVATAR_SIZE: u32 = 32;

const fn checkbox(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::Boolean, description)
}

/// A number, or the empty value of a cleared input (saved as 0).
const fn number(description: &'static str) -> ArgSchema {
    ArgSchema {
        pattern: Some(ArgPattern::Empty),
        ..ArgSchema::of(ArgKind::IntegerOrString, description)
    }
}

const fn string(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::String, description)
}

/// `get_value_properties()`.
const VALUE_PROPERTIES: [(&str, ArgSchema); 25] = [
    (
        "default_pingback_flag",
        checkbox("Whether to attempt to notify any blogs linked to from a post."),
    ),
    (
        "default_ping_status",
        checkbox("Whether new posts allow link notifications from other blogs (saved as open)."),
    ),
    (
        "default_comment_status",
        checkbox("Whether new posts allow people to submit comments (saved as open)."),
    ),
    (
        "require_name_email",
        checkbox("Whether comment authors must fill out their name and email."),
    ),
    (
        "comment_registration",
        checkbox("Whether users must be registered and logged in to comment."),
    ),
    (
        "close_comments_for_old_posts",
        checkbox("Whether comments on old posts are closed automatically."),
    ),
    (
        "close_comments_days_old",
        number("Age in days of the posts whose comments are closed."),
    ),
    (
        "show_comments_cookies_opt_in",
        checkbox("Whether to show the comments cookies opt-in checkbox."),
    ),
    (
        "thread_comments",
        checkbox("Whether threaded (nested) comments are enabled."),
    ),
    (
        "thread_comments_depth",
        number(
            "Number of levels for threaded (nested) comments; empty when the select has no levels to offer (nothing is posted, saved as 0).",
        ),
    ),
    (
        "page_comments",
        checkbox("Whether comments are broken into pages."),
    ),
    (
        "comments_per_page",
        number("Number of top level comments per page."),
    ),
    (
        "default_comments_page",
        ArgSchema {
            enum_values: Some(&["newest", "oldest"]),
            ..string("Comments page displayed by default: the last (newest) or the first (oldest).")
        },
    ),
    (
        "comment_order",
        ArgSchema {
            enum_values: Some(&["asc", "desc"]),
            ..string("Comments displayed at the top of each page: older (asc) or newer (desc).")
        },
    ),
    (
        "comments_notify",
        checkbox("Whether to email the author when anyone posts a comment."),
    ),
    (
        "moderation_notify",
        checkbox("Whether to email when a comment is held for moderation."),
    ),
    (
        "wp_notes_notify",
        checkbox("Whether to email when anyone posts a note."),
    ),
    (
        "comment_moderation",
        checkbox("Whether comments must be manually approved."),
    ),
    (
        "comment_previously_approved",
        checkbox("Whether comment authors must have a previously approved comment."),
    ),
    (
        "comment_max_links",
        number("Number of links to allow in a comment before holding it for moderation."),
    ),
    (
        "moderation_keys",
        string("Words that hold a comment for moderation, one per line."),
    ),
    (
        "disallowed_keys",
        string("Words that put a comment in the Trash, one per line."),
    ),
    ("show_avatars", checkbox("Whether avatars are shown.")),
    (
        "avatar_rating",
        ArgSchema {
            enum_values: Some(&["G", "PG", "R", "X", ""]),
            ..string("Maximum rating of the avatars shown, empty when none is chosen.")
        },
    ),
    (
        "avatar_default",
        string("Default avatar, empty when none is chosen."),
    ),
];

impl SettingsPage for DiscussionSettings {
    fn page(&self) -> &'static str {
        "discussion"
    }

    fn fields(&self, _p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(FIELDS.to_vec())
    }

    /// None: every site has them all.
    fn unavailable_fields(&self, _p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(Vec::new())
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
        discussion_settings(self, p, user)
    }

    /// `wp_admin_save_settings_page( 'discussion', $this->get_fields(),
    /// _wp_admin_discussion_settings_values_to_save( $values ), … )`.
    fn save(
        &self,
        p: &SettingsPorts,
        mut values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        // `_wp_admin_discussion_settings_values_to_save()`: a radio group without a checked button and the thread
        // depth select without options post nothing.
        for (field, value) in &mut values.values {
            if EMPTY_POSTS_NOTHING.contains(&field.as_str()) && *value == Value::from("") {
                *value = Value::Null;
            }
        }
        save_settings_page(p, self.page(), &FIELDS, values, self.checkbox_values())
    }
}

/// `wp_get_current_user()->user_email`: through the `users` area (unbound: empty, and `users` is unavailable).
fn user_email(
    p: &SettingsPorts,
    user: Option<u64>,
    unavailable: &mut Vec<&'static str>,
) -> Result<String, AdminError> {
    let Some(users) = &p.shell.users else {
        unavailable_area(unavailable, "users");
        return Ok(String::new());
    };
    let Some(user) = user else {
        return Ok(String::new());
    };
    let found = checked(p, users.user_by(UserField::Id, user.to_string().as_bytes()))?;
    Ok(found
        .map(|found| String::from_utf8_lossy(&found.email).into_owned())
        .unwrap_or_default())
}

/// `wp_admin_discussion_settings_avatar_defaults()`: the names keyed by option value, after the `avatar_defaults`
/// filter, cast to an array as PHP casts it.
fn avatar_defaults(p: &SettingsPorts) -> Result<Vec<(String, String)>, ShellFailure> {
    let defaults = Value::map(
        AVATAR_DEFAULTS
            .iter()
            .map(|(value, name)| (*value, Value::from(p.shell.helpers.translate(name)))),
    );
    let filtered = p
        .shell
        .hooks
        .apply_filters("avatar_defaults", &[defaults])?;
    Ok(match filtered {
        Value::Map(entries) => entries
            .into_iter()
            .map(|(value, name)| (value, php_text(&name)))
            .collect(),
        Value::List(names) => names
            .iter()
            .enumerate()
            .map(|(i, name)| (i.to_string(), php_text(name)))
            .collect(),
        Value::Null => Vec::new(),
        scalar => vec![("0".to_owned(), php_text(&scalar))],
    })
}

/// `wp_admin_discussion_settings_avatar_choices()`: each default avatar `{value, label, url}`, the URL the current
/// user's avatar with that default forced, 32 pixels, while avatars are forced on. With `avatars` unbound, no URL.
fn avatar_choices(
    p: &SettingsPorts,
    email: &str,
    unavailable: &mut Vec<&'static str>,
) -> Result<Vec<Value>, AdminError> {
    if p.avatars.is_none() {
        unavailable_area(unavailable, "avatars");
    }
    let forced = p.avatars.as_ref().map(|_| p.helpers.force_show_avatars());
    let defaults = avatar_defaults(p).map_err(|failure| failed(&p.shell, failure))?;
    let mut choices = Vec::with_capacity(defaults.len());
    for (value, name) in defaults {
        let url = match &p.avatars {
            Some(avatars) => {
                let url = avatars.avatar_url(email, AVATAR_SIZE, &value, true);
                helpers_ok(p)?;
                url
            }
            None => String::new(),
        };
        choices.push(Value::map([
            ("value", Value::from(value.as_str())),
            ("label", Value::String(label(p, &name))),
            ("url", Value::String(url)),
        ]));
    }
    drop(forced);
    Ok(choices)
}

/// `_wp_admin_discussion_settings_print_avatar_list()`: the classic avatar list's markup, after the
/// `default_avatar_select` filter. A plugin failure stops it as it failed.
fn print_avatar_list(p: &SettingsPorts, email: &str) -> Result<String, ShellFailure> {
    let Some(avatars) = &p.avatars else {
        return Ok(String::new());
    };
    let kept = |p: &SettingsPorts| match p.shell.helpers.take_failure() {
        Some(failure) => Err(failure),
        None => Ok(()),
    };
    let defaults = avatar_defaults(p)?;
    let default = p
        .shell
        .options
        .get_option("avatar_default", Some(HookValue::Str("mystery".into())));
    kept(p)?;
    let default = default.map_err(|err| ShellFailure::Thrown {
        detail: format!("get_option( 'avatar_default' ) failed: {err:?}"),
    })?;

    // Avatars forced on while the choices are printed.
    let forced = p.helpers.force_show_avatars();
    let mut list = String::new();
    for (key, name) in defaults {
        let selected = if matches!(&*default.read(), HookValue::Str(d) if *d == key) {
            "checked=\"checked\" "
        } else {
            ""
        };
        let value = p.helpers.esc_attr(&key);
        kept(p)?;
        list.push_str(&format!(
            "\n\t<label><input type='radio' name='avatar_default' id='avatar_{key}' value='{value}' {selected}/> "
        ));
        list.push_str(&avatars.avatar_html(email, AVATAR_SIZE, &key, true));
        kept(p)?;
        list.push_str(&format!(" {name}</label><br />"));
    }
    drop(forced);

    let filtered = p
        .shell
        .hooks
        .apply_filters("default_avatar_select", &[Value::String(list)])?;
    Ok(php_text(&filtered))
}

/// `wp_admin_discussion_settings_max_thread_depth()`: the `thread_comments_depth_max` filter's answer, as an integer.
fn max_thread_depth(p: &SettingsPorts) -> Result<i64, AdminError> {
    let max = p
        .shell
        .hooks
        .apply_filters("thread_comments_depth_max", &[Value::Int(10)])
        .map_err(|failure| failed(&p.shell, failure))?;
    Ok(php_int(&hook_value(&max)))
}

/// `wp_admin_discussion_settings_thread_depth_choices()`: the levels from 2 to the maximum.
fn thread_depth_choices(p: &SettingsPorts) -> Result<Vec<Value>, AdminError> {
    let max = max_thread_depth(p)?;
    Ok((2..=max)
        .map(|level| {
            Value::map([
                ("value", Value::Int(level)),
                ("label", Value::String(level.to_string())),
            ])
        })
        .collect())
}

/// `wp_admin_discussion_settings_rating_choices()`.
fn rating_choices(p: &SettingsPorts) -> Vec<Value> {
    RATINGS
        .iter()
        .map(|(value, description)| {
            let description = p.shell.helpers.translate(description);
            Value::map([
                ("value", Value::from(*value)),
                ("label", Value::String(label(p, &description))),
            ])
        })
        .collect()
}

/// An option as the classic screen prints it: `''` for a missing option (`false`), null or anything not scalar.
fn raw_text(stored: &HookValue) -> String {
    match &*stored.read() {
        HookValue::Null | HookValue::Bool(false) | HookValue::Array(_) | HookValue::Opaque(_) => {
            String::new()
        }
        scalar => text(scalar),
    }
}

/// `_wp_admin_discussion_settings_shown_values( $avatar_values )`: each field's value as its control shows it, and
/// the fields whose stored value the controls cannot show, in screen order.
fn shown_values(
    p: &SettingsPorts,
    avatar_values: &[String],
) -> Result<(IndexMap<String, Value>, Vec<&'static str>), AdminError> {
    let mut values = IndexMap::new();
    let mut unshown = Vec::new();
    let max = max_thread_depth(p)?;

    for field in FIELDS {
        let stored = option(p, field)?;
        let missing = matches!(&*stored.read(), HookValue::Bool(false));
        let mut raw = raw_text(&stored);

        let value = if let Some((_, on, _)) = CHECKBOXES.iter().find(|(name, _, _)| *name == field)
        {
            if field == "wp_notes_notify" && missing {
                // The classic screen reads it with the default 1: checked.
                unshown.push(field);
                Value::Bool(true)
            } else {
                let checked = *on == raw;
                // Unchecked, the classic form posts nothing, which is saved empty.
                if !checked && !raw.is_empty() {
                    unshown.push(field);
                }
                Value::Bool(checked)
            }
        } else if NUMBER_FIELDS.contains(&field) {
            let number = php_int(&HookValue::Str(raw.clone()));
            // Anything but a whole number as text changes with a classic save (`absint()`).
            if number.to_string() != raw {
                unshown.push(field);
            }
            // A number input shows nothing for a value that is not a number.
            match numeric(&Value::String(raw.clone())) {
                Some(_) => Value::Int(number),
                None => Value::from(""),
            }
        } else {
            match field {
                "thread_comments_depth" => {
                    let depth = php_int(&HookValue::Str(raw.clone()));
                    if max < 2 {
                        // The select has no options: the classic form posts nothing, saved as 0.
                        if raw != "0" {
                            unshown.push(field);
                        }
                        Value::from("")
                    } else if depth < 2 || depth > max {
                        // A browser selects the first option when none is selected.
                        unshown.push(field);
                        Value::Int(2)
                    } else {
                        // Shown as its number (`05` as 5), which the classic form posts.
                        if depth.to_string() != raw {
                            unshown.push(field);
                        }
                        Value::Int(depth)
                    }
                }
                "default_comments_page" | "comment_order" => {
                    let options = if field == "comment_order" {
                        ["asc", "desc"]
                    } else {
                        ["newest", "oldest"]
                    };
                    if options.contains(&raw.as_str()) {
                        Value::String(raw)
                    } else {
                        unshown.push(field);
                        Value::from(options[0])
                    }
                }
                "avatar_rating" | "avatar_default" => {
                    if field == "avatar_default" && missing {
                        // The classic screen reads it with the default `mystery`.
                        raw = "mystery".into();
                    }
                    let known = if field == "avatar_rating" {
                        RATINGS.iter().any(|(rating, _)| *rating == raw)
                    } else {
                        avatar_values.contains(&raw)
                    };
                    // No radio button is checked: the classic form posts nothing.
                    let shown = if known { raw.clone() } else { String::new() };
                    if shown != raw || missing {
                        unshown.push(field);
                    }
                    Value::String(shown)
                }
                _ => Value::String(raw),
            }
        };
        values.insert(field.to_owned(), value);
    }
    Ok((values, unshown))
}

/// `wp_admin_get_discussion_settings()`.
fn discussion_settings(
    page: &DiscussionSettings,
    p: &SettingsPorts,
    user: Option<u64>,
) -> Result<IndexMap<String, Value>, AdminError> {
    // `_wp_admin_settings_page_load()`: the menu, which fires `admin_init` once per request.
    p.shell.menu.entries(user)?;
    let mut unavailable = Vec::new();

    let email = match &p.avatars {
        Some(_) => user_email(p, user, &mut unavailable)?,
        None => String::new(),
    };
    let avatars = avatar_choices(p, &email, &mut unavailable)?;
    // `wp_admin_discussion_settings_avatar_list_is_legacy()`.
    let legacy = p.shell.helpers.has_action("avatar_defaults")
        || p.shell.helpers.has_action("default_avatar_select");

    // In the legacy list, the choices are the filtered avatar defaults all the same.
    let avatar_values: Vec<String> = avatars
        .iter()
        .filter_map(|choice| match choice.get("value") {
            Some(Value::String(value)) => Some(value.clone()),
            _ => None,
        })
        .collect();
    let (mut data, mut unshown) = shown_values(p, &avatar_values)?;

    // The classic list is printed on the screen, while the capture runs, when it needs the avatars it shows.
    let printing = legacy && p.avatars.is_some();
    let printer = printing.then(|| {
        let ports = p.clone();
        let print: ActionPrinter = std::rc::Rc::new(move || print_avatar_list(&ports, &email));
        p.helpers
            .print_on_action(AVATAR_LIST, PRINT_AVATAR_LIST, print)
    });
    let (sections, areas) =
        capture_settings_sections(p, page.page(), &TABLE_SECTIONS, &[AVATAR_LIST]);
    drop(printer);
    for area in areas {
        unavailable_area(&mut unavailable, area);
    }
    let action = sections
        .actions
        .as_ref()
        .and_then(|actions| actions.get(AVATAR_LIST));
    if legacy && action.and_then(|a| a.get("error")) == Some(&Value::Bool(true)) {
        // The classic avatar list could not be displayed: no control shows the default avatar, so a save keeps it.
        unshown.retain(|field| *field != "avatar_default");
    }

    data.insert(
        "unshown".into(),
        Value::List(unshown.into_iter().map(Value::from).collect()),
    );
    data.insert(
        "choices".into(),
        Value::map([
            ("threadCommentsDepth", Value::List(thread_depth_choices(p)?)),
            ("avatarRating", Value::List(rating_choices(p))),
            ("avatarDefault", Value::List(avatars)),
        ]),
    );
    let avatar_html = match action.and_then(|a| a.get("html")) {
        Some(html) if printing => html.clone(),
        _ => Value::Null,
    };
    data.insert("avatarHtml".into(), avatar_html);
    let signup_disabled = p.shell.multisite && php_empty(&option(p, "users_can_register")?);
    data.insert(
        "flags".into(),
        Value::map([("signupDisabled", Value::Bool(signup_disabled))]),
    );
    data.insert("locked".into(), Value::List(Vec::new()));
    data.insert("multisite".into(), Value::Bool(p.shell.multisite));
    data.insert("legacySections".into(), sections.to_value());
    Ok(with_unavailable(data, &unavailable))
}
