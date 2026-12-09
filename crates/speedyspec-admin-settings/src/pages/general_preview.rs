//! The general screen's plain routes: `settings/general/preview` (`wp_admin_general_settings_preview()`: the date,
//! time and timezone texts for values that are not saved) and `settings/general/pending-admin-email`
//! (`wp_admin_dismiss_pending_admin_email()`), with the preview texts the read body shares.
//!
//! Neither fires a hook of its own: the preview's `pre_option_*` callbacks are added and removed by a helper (Memento:
//! its guard removes them on every path), and the dismissal only deletes options.

use indexmap::IndexMap;
use speedyspec_admin::{error_body_reply, error_reply};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::invalid_param_details;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_empty;

use super::general::INVALID_TIMEZONE;
use super::{helpers_ok, option, php_float, php_int, php_trim, text};
use crate::controller::{check_args, forbidden, param};
use crate::legacy_args::{php_text, sanitize_value, validate_value};
use crate::save::checked;
use crate::{
    ArgKind, ArgSchema, GeneralSettings, SettingsPage, SettingsPorts, SettingsPortsFactory,
};

/// The preview's arguments, as the reference declares them.
const PREVIEW_ARGS: [(&str, ArgSchema); 3] = [
    (
        "date_format",
        ArgSchema {
            max_length: Some(100),
            ..ArgSchema::of(ArgKind::String, "Date format to preview.")
        },
    ),
    (
        "time_format",
        ArgSchema {
            max_length: Some(100),
            ..ArgSchema::of(ArgKind::String, "Time format to preview.")
        },
    ),
    (
        "timezone_string",
        ArgSchema::of(
            ArgKind::String,
            "Timezone to preview: a timezone identifier or a manual offset such as UTC+2.",
        ),
    ),
];

/// `GET settings/general/preview`.
pub struct GeneralPreview {
    pub ports: SettingsPortsFactory,
}

impl PlainRouteHandler for GeneralPreview {
    /// The arguments checked against their schema, `get_item_permissions_check()`, then `get_preview()`.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let names: Vec<&str> = PREVIEW_ARGS.iter().map(|(name, _)| *name).collect();
        let invalid = check_args(&p, call, &names, |name, value, translate| {
            let schema = schema_of(name);
            let plural =
                |single: &str, many: &str, n: i64| p.helpers.translate_plural(single, many, n);
            let sprintf = |format: &str, args: &[HookValue]| p.helpers.wp_sprintf(format, args);
            validate_value(value, schema, name, translate, &plural, &sprintf)
        });
        if !invalid.is_empty() {
            return Ok(invalid_param_details(&p.shell, &invalid));
        }
        let capability = match GeneralSettings.read_capability(&p, call.user) {
            Ok(capability) => capability,
            Err(error) => return Ok(error_reply(error)),
        };
        if !p.shell.identity.can(call.user, &capability, &[]) {
            return Ok(error_reply(forbidden(&p, call)));
        }
        let given = |name: &str| {
            param(call, name).map(|value| php_text(&sanitize_value(value, schema_of(name))))
        };
        let args = PreviewArgs {
            date_format: given("date_format"),
            time_format: given("time_format"),
            timezone_string: given("timezone_string"),
        };
        Ok(match preview(&p, &args) {
            Ok(Preview::Texts(texts)) => AdminReply::ok(Value::Map(texts)),
            Ok(Preview::InvalidTimezone) => invalid_timezone_reply(&p),
            Err(error) => error_reply(error),
        })
    }
}

/// `DELETE settings/general/pending-admin-email`.
pub struct DismissPendingAdminEmail {
    pub ports: SettingsPortsFactory,
}

impl PlainRouteHandler for DismissPendingAdminEmail {
    /// `get_item_permissions_check()`, then `wp_admin_dismiss_pending_admin_email()` (`adminhash` and
    /// `new_admin_email` deleted), answering the general settings.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let page = GeneralSettings;
        let capability = match page.read_capability(&p, call.user) {
            Ok(capability) => capability,
            Err(error) => return Ok(error_reply(error)),
        };
        if !p.shell.identity.can(call.user, &capability, &[]) {
            return Ok(error_reply(forbidden(&p, call)));
        }
        let dismissed = checked(&p, p.shell.options.delete_option("adminhash"))
            .and_then(|_| checked(&p, p.shell.options.delete_option("new_admin_email")))
            .and_then(|_| page.settings(&p, call.user));
        Ok(match dismissed {
            Ok(settings) => AdminReply::ok(Value::Map(settings)),
            Err(error) => error_reply(error),
        })
    }
}

fn schema_of(name: &str) -> &'static ArgSchema {
    PREVIEW_ARGS
        .iter()
        .find(|(arg, _)| *arg == name)
        .map(|(_, schema)| schema)
        .expect("a declared preview argument")
}

/// The values a preview is for; each absent one is the current setting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PreviewArgs {
    pub date_format: Option<String>,
    pub time_format: Option<String>,
    pub timezone_string: Option<String>,
}

/// What a preview gives: its texts, or the invalid timezone error.
pub(crate) enum Preview {
    Texts(IndexMap<String, Value>),
    InvalidTimezone,
}

/// `wp_admin_general_settings_preview( $args )`: the formats sanitized as a save sanitizes them; a timezone is applied
/// (`pre_option_timezone_string` and `pre_option_gmt_offset` at `PHP_INT_MAX`) while the texts are built and removed
/// after, on every path; a timezone the selector does not offer, or that PHP refuses, is
/// [`Preview::InvalidTimezone`].
pub(crate) fn preview(p: &SettingsPorts, args: &PreviewArgs) -> Result<Preview, AdminError> {
    let format = |given: &Option<String>, name: &str| -> Result<String, AdminError> {
        let format = match given {
            Some(format) => {
                let sanitized = p
                    .helpers
                    .sanitize_option(name, HookValue::Str(php_trim(format).to_owned()));
                helpers_ok(p)?;
                sanitized
            }
            None => option(p, name)?,
        };
        Ok(text(&format))
    };
    let date_format = format(&args.date_format, "date_format")?;
    let time_format = format(&args.time_format, "time_format")?;

    let timezone = match &args.timezone_string {
        Some(choice) => match parse_timezone(p, choice)? {
            Some(timezone) => Some(timezone),
            None => return Ok(Preview::InvalidTimezone),
        },
        None => None,
    };
    // Removed when it drops: after the texts, on an error, and on a panic.
    let _applied = timezone.map(|(zone, offset)| p.helpers.preview_timezone(&zone, offset));
    build_preview(p, &date_format, &time_format)
}

/// `wp_admin_general_settings_parse_timezone( $choice )`: a manual offset the selector offers (as the sanitized
/// `gmt_offset` and an empty timezone string), or an identifier `timezone_identifiers_list( ALL_WITH_BC )` has (with
/// no offset); `None` for anything else.
fn parse_timezone(
    p: &SettingsPorts,
    choice: &str,
) -> Result<Option<(String, HookValue)>, AdminError> {
    if choice.is_empty() {
        return Ok(None);
    }
    if is_manual_offset(choice) {
        let offered = p.helpers.timezone_choices().into_iter().any(|group| {
            group.options.iter().any(|(value, _)| {
                (value.starts_with("UTC+") || value.starts_with("UTC-")) && value == choice
            })
        });
        if !offered {
            return Ok(None);
        }
        // `preg_replace( '/UTC\+?/', '', $choice )`.
        let offset = choice.replace("UTC+", "").replace("UTC", "");
        let offset = p
            .helpers
            .sanitize_option("gmt_offset", HookValue::Str(offset));
        helpers_ok(p)?;
        return Ok(Some((String::new(), offset)));
    }
    let known = p
        .helpers
        .timezone_identifiers_list()
        .iter()
        .any(|zone| zone == choice);
    Ok(known.then(|| (choice.to_owned(), HookValue::Null)))
}

/// `preg_match( '/^UTC[+-]/', $zone )`.
fn is_manual_offset(zone: &str) -> bool {
    zone.strip_prefix("UTC")
        .is_some_and(|rest| rest.starts_with(['+', '-']))
}

/// `wp_admin_general_settings_timezone_value()`: the timezone string, or for a site without one (or with an old
/// `Etc/GMT` mapping) the manual offset as `UTC+0`, `UTC-5`, `UTC+5.5` and so on.
pub(crate) fn timezone_value(p: &SettingsPorts) -> Result<String, AdminError> {
    let current_offset = option(p, "gmt_offset")?;
    let mut zone = text(&option(p, "timezone_string")?);
    // Remove old Etc mappings. Fallback to gmt_offset.
    if zone.contains("Etc/GMT") {
        zone.clear();
    }
    if zone.is_empty() || zone == "0" {
        zone = if php_int(&current_offset) == 0 {
            "UTC+0".into()
        } else if php_float(&current_offset) < 0.0 {
            format!("UTC{}", text(&current_offset))
        } else {
            format!("UTC+{}", text(&current_offset))
        };
    }
    Ok(zone)
}

/// `_wp_admin_general_settings_build_preview( $date_format, $time_format )`, for the timezone settings in effect.
fn build_preview(
    p: &SettingsPorts,
    date_format: &str,
    time_format: &str,
) -> Result<Preview, AdminError> {
    let helpers = p.helpers.as_ref();
    let translate = |text: &str| p.shell.helpers.translate(text);
    let sentence = |format: String, value: Option<String>| {
        Value::map([
            ("format", Value::String(format)),
            ("value", value.map_or(Value::Null, Value::String)),
        ])
    };
    let timezone_format = helpers.translate_with_context("Y-m-d H:i:s", "timezone date format");

    let current_offset = option(p, "gmt_offset")?;
    let zone = timezone_value(p)?;
    let check_zone_info = !zone.starts_with("UTC+") && !zone.starts_with("UTC-");

    let mut preview = IndexMap::new();
    preview.insert(
        "dateFormat".to_owned(),
        Value::String(helpers.date_i18n(date_format, false)),
    );
    preview.insert(
        "timeFormat".to_owned(),
        Value::String(helpers.date_i18n(time_format, false)),
    );
    let utc = sentence(
        translate("Universal time is %s."),
        Some(helpers.date_i18n(&timezone_format, true)),
    );
    preview.insert("utcTime".to_owned(), utc);
    preview.insert("localTime".to_owned(), Value::Null);
    preview.insert(
        "timezoneAbbr".to_owned(),
        Value::String(helpers.wp_date("T", None)),
    );
    preview.insert("dstNotice".to_owned(), Value::Null);

    if !php_empty(&option(p, "timezone_string")?) || !php_empty(&current_offset) {
        let local = sentence(
            translate("Local time is %s."),
            Some(helpers.date_i18n(&timezone_format, false)),
        );
        preview.insert("localTime".to_owned(), local);
    }

    if check_zone_info && !zone.is_empty() && zone != "0" {
        // `new DateTimeZone( $tzstring )` throws for a zone PHP cannot use after all.
        let Some(dst) = helpers.timezone_in_dst(&zone) else {
            helpers_ok(p)?;
            return Ok(Preview::InvalidTimezone);
        };
        let now = if dst {
            "This timezone is currently in daylight saving time."
        } else {
            "This timezone is currently in standard time."
        };
        let mut notice = vec![sentence(translate(now), None)];
        if helpers.timezone_identifiers_list().contains(&zone) {
            // The next transition, if any.
            notice.push(match helpers.next_timezone_transition(&zone) {
                Some(transition) => {
                    let format = if transition.is_dst {
                        "Daylight saving time begins on: %s."
                    } else {
                        "Standard time begins on: %s."
                    };
                    let when =
                        helpers.wp_date(&translate("F j, Y g:i a"), Some(transition.timestamp));
                    sentence(translate(format), Some(when))
                }
                None => sentence(
                    translate("This timezone does not observe daylight saving time."),
                    None,
                ),
            });
        }
        preview.insert("dstNotice".to_owned(), Value::List(notice));
    }
    helpers_ok(p)?;
    Ok(Preview::Texts(preview))
}

/// `_wp_admin_invalid_timezone_error()`'s message, code and data.
fn invalid_timezone(p: &SettingsPorts) -> (String, Value) {
    let translate = |text: &str| p.shell.helpers.translate(text);
    let message = translate("Invalid parameter(s): %s").replacen("%s", "timezone_string", 1);
    let data = Value::map([
        ("status", Value::Int(400)),
        (
            "params",
            Value::map([(
                "timezone_string",
                Value::String(translate(INVALID_TIMEZONE)),
            )]),
        ),
    ]);
    (message, data)
}

/// `_wp_admin_invalid_timezone_error()` as the answer: 400 `rest_invalid_param` with `params.timezone_string`.
fn invalid_timezone_reply(p: &SettingsPorts) -> AdminReply {
    let (message, data) = invalid_timezone(p);
    error_body_reply(400, "rest_invalid_param", message, data)
}

/// `_wp_admin_invalid_timezone_error()` as a property of the read body: the `WP_Error`'s public properties.
pub(crate) fn invalid_timezone_object(p: &SettingsPorts) -> Value {
    let (message, data) = invalid_timezone(p);
    Value::map([
        (
            "errors",
            Value::map([(
                "rest_invalid_param",
                Value::List(vec![Value::String(message)]),
            )]),
        ),
        ("error_data", Value::map([("rest_invalid_param", data)])),
    ])
}
