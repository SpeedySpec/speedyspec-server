//! At a Glance: `_wp_admin_dashboard_right_now()` ([`right_now`]), with its version line
//! (`_wp_admin_dashboard_version()`, [`version`]) and storage quota (`_wp_admin_dashboard_quota()`, [`quota`]). The
//! comment counts are 7C's `glance_comments` (Ruling C9), which checks no capability.
//!
//! The hooks fire in the reference's order: `wp_count_posts` (inside `Posts`), `dashboard_glance_items`,
//! `privacy_on_link_title` and `privacy_on_link_text`, the captured `rightnow_end` and `activity_box_end` (core's
//! `wp_dashboard_quota` not run), then `update_right_now_text`.
//!
//! Pattern: Transaction Script (one per reference function).

use speedyspec_admin::text::sprintf;
use speedyspec_admin_content::comments::glance_comments;
use speedyspec_admin_content::{ContentPorts, php_int, php_string};
use speedyspec_admin_contracts::{AdminContext, AdminError};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{get, is_empty};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::PostTypeName;

use super::{WidgetEnv, WidgetOutcome, captured_html, outcome_of, widget_failed};
use crate::text::dashboard_path;

/// Core's quota callback on `activity_box_end`, which the widget answers as data ([`quota`]).
const QUOTA_CALLBACK: &str = "wp_dashboard_quota";

/// A property of the object `wp_count_posts()` answered; `None` for anything else (a filter may answer anything).
fn property<'a>(object: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    match object {
        PhpValue::Object { properties, .. } => get(properties, name),
        _ => None,
    }
}

/// `(int) $value` of a count.
fn count_of(value: &PhpValue) -> i64 {
    match value {
        PhpValue::Int(i) => *i,
        PhpValue::Float(f) if f.is_finite() => *f as i64,
        PhpValue::Bool(b) => i64::from(*b),
        PhpValue::Str(bytes) => php_int(&Value::from(String::from_utf8_lossy(bytes).as_ref())),
        _ => 0,
    }
}

/// PHP's truth of a value.
pub(crate) fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::String(s) => !(s.is_empty() || s == "0"),
        Value::Binary(b) => !(b.is_empty() || b.as_slice() == b"0"),
        Value::List(items) => !items.is_empty(),
        Value::Map(map) => !map.is_empty(),
        Value::DateTime(_) => true,
    }
}

/// PHP's truth of an option's value.
fn option_truthy(value: &HookValue) -> bool {
    match value {
        HookValue::Null => false,
        HookValue::Bool(b) => *b,
        HookValue::Int(i) => *i != 0,
        HookValue::Float(f) => *f != 0.0,
        HookValue::Str(s) => !s.is_empty() && s != "0",
        HookValue::Bytes(b) => !b.is_empty() && b.as_slice() != b"0",
        HookValue::Array(items) => !items.is_empty(),
        _ => true,
    }
}

/// `strval()` of an item: arrays are `Array`, as PHP converts them.
fn strval(value: &Value) -> String {
    match value {
        Value::List(_) | Value::Map(_) => "Array".to_owned(),
        other => php_string(other),
    }
}

/// `array_values( array_map( 'strval', (array) $elements ) )`.
fn glance_items(elements: &Value) -> Value {
    let items: Vec<Value> = match elements {
        Value::List(items) => items.iter().map(|i| Value::from(strval(i))).collect(),
        Value::Map(map) => map.values().map(|i| Value::from(strval(i))).collect(),
        Value::Null => Vec::new(),
        scalar => vec![Value::from(strval(scalar))],
    };
    Value::List(items)
}

/// `_wp_admin_dashboard_right_now()` for the signed-in `env.user`: `{counts, comments, glanceItems, version,
/// searchEngines, quota, actions}`. `posts` unbound: the widget is unavailable. `comments` unbound: `comments` is
/// `null` and `comments` is listed. A port or a callback that fails fails the widget.
pub fn right_now(p: &ContentPorts, env: &WidgetEnv<'_>) -> WidgetOutcome {
    match build(p, env) {
        Ok((data, unavailable)) if unavailable.is_empty() => WidgetOutcome::Data(data),
        Ok((data, unavailable)) => WidgetOutcome::Partial(data, unavailable),
        Err(error) => outcome_of(error),
    }
}

fn build(p: &ContentPorts, env: &WidgetEnv<'_>) -> Result<(Value, Vec<&'static str>), AdminError> {
    let posts = speedyspec_admin_content::errors::require(&p.posts, "posts")?;
    let h = p.helpers.as_ref();
    let user = Some(env.user);
    let mut unavailable = Vec::new();

    let mut counts = Vec::with_capacity(2);
    for post_type in ["post", "page"] {
        let num_posts = posts
            .count_posts(&PostTypeName::new(post_type), "")
            .map_err(|_| widget_failed())?;
        let Some(publish) = property(&num_posts, "publish").filter(|p| !is_empty(p)) else {
            continue;
        };
        let publish = count_of(publish);
        let n = u64::try_from(publish).unwrap_or(0);
        let text = if post_type == "post" {
            h.translate_plural("%s Published post", "%s Published posts", n)
        } else {
            h.translate_plural("%s Published page", "%s Published pages", n)
        };
        let url = match h.post_type_cap(post_type, "edit_posts") {
            Some(cap) if p.identity.can(user, &cap, &[]) => Value::from(format!(
                "edit.php?post_status=publish&post_type={post_type}"
            )),
            _ => Value::Null,
        };
        counts.push(Value::map([
            ("type", Value::from(post_type)),
            (
                "text",
                Value::from(sprintf(&text, &[&h.number_format_i18n(n)])),
            ),
            ("url", url),
        ]));
    }

    let comments = match glance_comments(p, user) {
        Ok(comments) => comments,
        Err(AdminError::Unavailable { .. }) => {
            unavailable.push("comments");
            Value::Null
        }
        Err(error) => return Err(error),
    };

    let elements = p
        .hooks
        .apply_filters("dashboard_glance_items", &[Value::List(Vec::new())])
        .map_err(|_| widget_failed())?;
    let glance_items = if truthy(&elements) {
        glance_items(&elements)
    } else {
        Value::Null
    };

    let mut search_engines = Value::Null;
    if env.context == AdminContext::Site && p.identity.can(user, "manage_options", &[]) {
        let public = p
            .options
            .get_option("blog_public", None)
            .map_err(|_| widget_failed())?;
        if !option_truthy(&public.read()) {
            let title = p
                .hooks
                .apply_filters("privacy_on_link_title", &[Value::from("")])
                .map_err(|_| widget_failed())?;
            let text = p
                .hooks
                .apply_filters(
                    "privacy_on_link_text",
                    &[Value::from(h.translate("Search engines discouraged"))],
                )
                .map_err(|_| widget_failed())?;
            search_engines = Value::map([
                ("title", Value::from(php_string(&title))),
                ("text", Value::from(php_string(&text))),
                ("url", Value::from("options-reading.php")),
            ]);
        }
    }

    let mut actions = Value::Null;
    if h.has_other_callbacks("rightnow_end", &[])
        || h.has_other_callbacks("activity_box_end", &[QUOTA_CALLBACK])
    {
        actions = captured_html(
            env.scope,
            &["rightnow_end", "activity_box_end"],
            &[QUOTA_CALLBACK],
        )
        .map_or(Value::Null, Value::from);
    }

    let version = version(p, env.user)?;
    let quota = if h.has_callback("activity_box_end", QUOTA_CALLBACK) {
        quota(p, env.user)?
    } else {
        Value::Null
    };

    Ok((
        Value::map([
            ("counts", Value::List(counts)),
            ("comments", comments),
            ("glanceItems", glance_items),
            ("version", version),
            ("searchEngines", search_engines),
            ("quota", quota),
            ("actions", actions),
        ]),
        unavailable,
    ))
}

/// `_wp_admin_dashboard_version()`: `{version, theme, themesUrl, text, update}`. `text` is the line
/// `update_right_now_text` filtered, only when a callback is hooked on it; `update` the "Update to" button for a user
/// who may update WordPress, when an upgrade is offered.
pub fn version(p: &ContentPorts, user: u64) -> Result<Value, AdminError> {
    let h = p.helpers.as_ref();
    // `wp_get_theme()` once, before the capability check; every read below is of that object.
    h.load_theme();
    let can_switch = p.identity.can(Some(user), "switch_themes", &[]);

    let mut text = Value::Null;
    if h.has_other_callbacks("update_right_now_text", &[]) {
        // `(string) $theme` (its escaped name): in the link now, else late, when `sprintf()` reads its arguments.
        let link =
            can_switch.then(|| sprintf("<a href=\"themes.php\">%1$s</a>", &[&h.theme_name(true)]));
        let content = h.translate("WordPress %1$s running %2$s theme.");
        let content = p
            .hooks
            .apply_filters("update_right_now_text", &[Value::from(content)])
            .map_err(|_| widget_failed())?;
        let version = h.wp_version();
        let theme_name = link.unwrap_or_else(|| h.theme_name(true));
        // A plugin's format: PHP's `sprintf()`, whose `ValueError` or `ArgumentCountError` fails the widget.
        let line = h.sprintf(
            &php_string(&content),
            &[Value::from(version), Value::from(theme_name)],
        );
        if h.take_failure().is_some() {
            return Err(widget_failed());
        }
        text = Value::from(line);
    }

    let mut update = Value::Null;
    if p.identity.can(Some(user), "update_core", &[]) {
        let cur = h.preferred_core_update();
        let upgrade = cur
            .as_ref()
            .and_then(|cur| cur.get("response"))
            .is_some_and(|response| *response == Value::from("upgrade"));
        if upgrade {
            let label = h.translate("Update to %s");
            let current = cur
                .as_ref()
                .and_then(|cur| cur.get("current"))
                .filter(|current| truthy(current))
                .map_or_else(|| h.translate("Latest"), php_string);
            update = Value::map([
                ("text", Value::from(sprintf(&label, &[&current]))),
                (
                    "url",
                    Value::from(dashboard_path(
                        h,
                        p.multisite,
                        &h.network_admin_url_to("update-core.php"),
                    )),
                ),
            ]);
        }
    }

    Ok(Value::map([
        ("version", Value::from(h.wp_version())),
        ("theme", Value::from(h.theme_name(false))),
        (
            "themesUrl",
            if can_switch {
                Value::from("themes.php")
            } else {
                Value::Null
            },
        ),
        ("text", text),
        ("update", update),
    ]))
}

/// `_wp_admin_dashboard_quota()`: on a multisite, for a user who may upload files, unless the quota check is off:
/// `{allowed{text}, used{text, warning}, url}`, the use as a percentage of the quota (100 when over it), a warning
/// from 70%; `null` otherwise. A quota of 0 with nothing over it divides by zero, which fails the widget as PHP's
/// `DivisionByZeroError` does.
pub fn quota(p: &ContentPorts, user: u64) -> Result<Value, AdminError> {
    let h = p.helpers.as_ref();
    if !p.multisite || !p.identity.can(Some(user), "upload_files", &[]) {
        return Ok(Value::Null);
    }
    let Some((quota, used)) = h.space_quota() else {
        return Ok(Value::Null);
    };
    let percent_used = if used > quota {
        100.0
    } else if quota == 0.0 {
        return Err(widget_failed());
    } else {
        (used / quota) * 100.0
    };
    let warning = percent_used >= 70.0;
    // `$percentused = number_format( $percentused )`, before the texts.
    let percent_used = h.number_format(percent_used, 0);
    let allowed = sprintf(
        &h.translate("%s MB Space Allowed"),
        &[&h.number_format_decimals(quota, 0)],
    );
    // `number_format_i18n( round( $used, 2 ), 2 )`: rounding twice to two places is rounding once.
    let used = sprintf(
        &h.translate("%1$s MB (%2$s%%) Space Used"),
        &[&h.number_format_decimals(used, 2), &percent_used],
    );
    Ok(Value::map([
        ("allowed", Value::map([("text", Value::from(allowed))])),
        (
            "used",
            Value::map([
                ("text", Value::from(used)),
                ("warning", Value::Bool(warning)),
            ]),
        ),
        (
            "url",
            Value::from(dashboard_path(h, p.multisite, &h.admin_url("upload.php"))),
        ),
    ]))
}
