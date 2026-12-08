//! `settings/all` (Strategy): the reference's `WP_REST_Admin_All_Settings_Controller` over
//! `wp-includes/admin/settings-all.php` (`wp_admin_get_all_settings()`, `wp_admin_save_all_settings()` and their
//! helpers), the screen `wp-admin/options.php` shows without a form: a row for every option.
//!
//! The rows come from the optional `rows` port (`OptionRows`, the options table in the database's `option_name`
//! order): unbound, a read has no row and lists `settings` in `unavailable`, and a save answers 501 before anything is
//! written. A connector API key (`connectors_*_api_key`) is masked here, before anything leaves the server: no read,
//! no save answer, no refusal holds it.
//!
//! The screen answers its save itself, as the reference overrides `update_item()`: the request is `changed` (option
//! name => new value, strings) with no plugin controls; a save reads the table twice (to check the changed rows, then
//! for the fresh rows), and its errors name the rows that can be changed.

use indexmap::IndexMap;
use speedyspec_admin::error_body_reply;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply};
use speedyspec_admin_shell::errors::{error, failed};
use speedyspec_admin_shell::{
    OptionsPageArgs, OptionsPageSettings, SettingsError, update_options_page,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpValue, is_serialized, maybe_unserialize};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_settings_contracts::{OptionRow, OptionRows};

use super::{php_trim, with_unavailable};
use crate::controller::{param, prepare_errors};
use crate::legacy_args::{hook_value, php_text, sanitize_value};
use crate::save::checked;
use crate::{ArgKind, ArgSchema, SettingsPage, SettingsPorts, SubmittedValues};

/// The All Settings screen.
#[derive(Default)]
pub struct AllSettings;

/// The option group of the screen.
const PAGE: &str = "options";

/// What a row of serialized data other than a string shows.
const SERIALIZED_DATA: &str = "SERIALIZED DATA";

/// What the options table's mapper puts for each byte sequence that is not UTF-8 (`OptionRow` holds strings).
const LOSSY: char = '\u{FFFD}';

/// The bullet a masked key shows for each hidden character.
const BULLET: &str = "\u{2022}";

/// `get_value_properties()` (and `get_update_args()`): the changed rows.
const VALUE_PROPERTIES: [(&str, ArgSchema); 1] = [(
    "changed",
    ArgSchema {
        required: true,
        ..ArgSchema::of(
            ArgKind::StringMap,
            "New values of the changed rows, keyed by option name. Rows not given keep their values.",
        )
    },
)];

/// The refusal of a site administrator's save on a network.
const UNREGISTERED: &str =
    "Sorry, you are not allowed to modify unregistered settings for this site.";

impl SettingsPage for AllSettings {
    fn page(&self) -> &'static str {
        PAGE
    }

    /// `wp_admin_all_settings_capability()`: on a network, `manage_network_options` for a user without it (as
    /// `options.php` refuses them); otherwise `manage_options` after `option_page_capability_options`.
    fn read_capability(&self, p: &SettingsPorts, user: Option<u64>) -> Result<String, AdminError> {
        if p.shell.multisite && !p.shell.identity.can(user, "manage_network_options", &[]) {
            return Ok("manage_network_options".into());
        }
        let capability = p
            .shell
            .hooks
            .apply_filters(
                "option_page_capability_options",
                &[Value::from("manage_options")],
            )
            .map_err(|failure| failed(&p.shell, failure))?;
        Ok(php_text(&capability))
    }

    /// The screen has no plugin controls: its save takes `changed` only.
    fn legacy_args(&self) -> bool {
        false
    }

    /// `update_item_permissions_check()`: on a network, a user without `manage_network_options` is refused; then the
    /// options table, which the save reads (unbound: 501, nothing written).
    fn authorize_save(&self, p: &SettingsPorts, call: &AdminCall) -> Result<(), AdminError> {
        if p.shell.multisite
            && !p
                .shell
                .identity
                .can(call.user, "manage_network_options", &[])
        {
            let status = if call.user.is_some() { 403 } else { 401 };
            return Err(error(
                "rest_forbidden",
                p.shell.helpers.translate(UNREGISTERED),
                status,
            ));
        }
        if p.rows.is_none() {
            return Err(unavailable());
        }
        Ok(())
    }

    /// The rows that can be changed are the site's options, read with the save
    /// (`wp_admin_all_settings_editable_names()`): the screen has no fixed field.
    fn fields(&self, _p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(Vec::new())
    }

    /// None: the rows are the site's options.
    fn unavailable_fields(&self, _p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(Vec::new())
    }

    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        &[]
    }

    fn value_properties(&self) -> &'static [(&'static str, ArgSchema)] {
        &VALUE_PROPERTIES
    }

    /// `(array) $request->get_param( 'changed' )`, sanitized as its schema says (each value a string).
    fn submitted_values(&self, call: &AdminCall) -> Option<Vec<(String, Value)>> {
        let changed =
            match param(call, "changed").map(|v| sanitize_value(v, &VALUE_PROPERTIES[0].1)) {
                Some(Value::Map(entries)) => entries.into_iter().collect(),
                _ => Vec::new(),
            };
        Some(changed)
    }

    fn settings(
        &self,
        p: &SettingsPorts,
        user: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        p.shell.menu.entries(user)?;
        let Some(rows) = &p.rows else {
            let body = IndexMap::from([("rows".to_owned(), Value::List(Vec::new()))]);
            return Ok(with_unavailable(body, &["settings"]));
        };
        Ok(body(&shown_rows(p, rows.as_ref())?))
    }

    /// `save()`: `wp_admin_save_all_settings( $values )`'s settings errors; a refusal is one `error` of `options`.
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        Ok(match save_all(p, values.user, &values.values)? {
            Saved::Done(errors) | Saved::Errors { errors, .. } => errors,
            Saved::Refused { code, message, .. } => vec![SettingsError {
                setting: PAGE.into(),
                code: code.into(),
                message,
                kind: "error".into(),
            }],
        })
    }

    /// `update_item()`: the save, then its refusal as it is, or the fresh rows (read once, after the save) with the
    /// errors matched to the rows that can be changed: 400 `admin_settings_errors` with the `settings` when one is an
    /// `error`, else the rows and the `notices`. Whoever may save may read: the read capability is not asked again.
    fn update(
        &self,
        p: &SettingsPorts,
        call: &AdminCall,
        values: &SubmittedValues,
    ) -> Option<Result<AdminReply, AdminError>> {
        Some(update_all(p, call, values))
    }

    /// `get_field_for_error()`: the error's setting, when it is a row that can be changed.
    fn field_for_error(
        &self,
        p: &SettingsPorts,
        e: &SettingsError,
    ) -> Result<Option<String>, AdminError> {
        let Some(rows) = &p.rows else {
            return Ok(None);
        };
        let rows = shown_rows(p, rows.as_ref())?;
        Ok(editable(&rows)
            .contains(&e.setting.as_str())
            .then(|| e.setting.clone()))
    }
}

/// One row of the screen (Value Object): `reason` is why it cannot be changed (`serialized`, `masked`, `constant`,
/// `not_utf8`).
struct ShownRow {
    name: String,
    value: String,
    reason: Option<&'static str>,
}

impl ShownRow {
    /// `{name, value, editable, multiline, reason}`.
    fn to_value(&self) -> Value {
        Value::map([
            ("name", Value::from(self.name.as_str())),
            ("value", Value::from(self.value.as_str())),
            ("editable", Value::Bool(self.reason.is_none())),
            ("multiline", Value::Bool(self.value.contains('\n'))),
            ("reason", self.reason.map_or(Value::Null, Value::from)),
        ])
    }
}

/// `{rows}`.
fn body(rows: &[ShownRow]) -> IndexMap<String, Value> {
    IndexMap::from([(
        "rows".to_owned(),
        Value::List(rows.iter().map(ShownRow::to_value).collect()),
    )])
}

/// The names of the rows that can be changed, in screen order.
fn editable(rows: &[ShownRow]) -> Vec<&str> {
    rows.iter()
        .filter(|row| row.reason.is_none())
        .map(|row| row.name.as_str())
        .collect()
}

/// `wp_admin_get_all_settings()`'s rows: every row of the table in its order but those without a name, each shown as
/// the classic screen shows it, decided in order: serialized data other than a string (`SERIALIZED DATA`), a
/// connector API key (masked, a serialized string's too), a serialized string (as the string), the stored value; a
/// row still editable is fixed when it is `home` or `siteurl` and `WP_HOME` or `WP_SITEURL` is defined, and one whose
/// name or value was not UTF-8 in the table is not editable (`not_utf8`).
fn shown_rows(p: &SettingsPorts, rows: &dyn OptionRows) -> Result<Vec<ShownRow>, AdminError> {
    let rows = checked(p, rows.all())?;
    Ok(rows
        .into_iter()
        .filter(|row| !row.name.is_empty())
        .map(|row| shown_row(p, row))
        .collect())
}

fn shown_row(p: &SettingsPorts, OptionRow { name, value: raw }: OptionRow) -> ShownRow {
    let raw_lossy = raw.contains(LOSSY);
    let serialized = is_serialized(raw.as_bytes(), true);
    let (value, mut reason) = if serialized && !is_serialized_string(&raw) {
        (SERIALIZED_DATA.to_owned(), Some("serialized"))
    } else if is_connector_key(&name) {
        // The name is checked before the value is shown: a key stored as a serialized string is masked too.
        let key = if serialized { unserialized(&raw) } else { raw };
        let masked = if key.len() <= 4 {
            BULLET.repeat(key.len())
        } else {
            p.helpers.connectors_mask_api_key(&key)
        };
        (masked, Some("masked"))
    } else if serialized {
        (unserialized(&raw), None)
    } else {
        (raw, None)
    };
    let constant = match name.as_str() {
        "home" => Some("WP_HOME"),
        "siteurl" => Some("WP_SITEURL"),
        _ => None,
    };
    if reason.is_none() && constant.is_some_and(|constant| p.helpers.constant(constant).is_some()) {
        reason = Some("constant");
    }
    // A name or value the table's mapper could not read as UTF-8 (it marks each bad sequence with U+FFFD): what is
    // shown is not what is stored, so the row is never posted back.
    if reason.is_none() && (name.contains(LOSSY) || raw_lossy) {
        reason = Some("not_utf8");
    }
    ShownRow {
        name,
        value,
        reason,
    }
}

/// `_wp_admin_all_settings_is_connector_key()`.
fn is_connector_key(name: &str) -> bool {
    name.starts_with("connectors_") && name.ends_with("_api_key")
}

/// `is_serialized_string()`.
fn is_serialized_string(data: &str) -> bool {
    let data = php_trim(data).as_bytes();
    data.len() >= 4
        && data[0] == b's'
        && data[1] == b':'
        && data.ends_with(b";")
        && data[data.len() - 2] == b'"'
}

/// `(string) maybe_unserialize( $raw )`: a string that does not unserialize is `false`, `''`.
fn unserialized(raw: &str) -> String {
    match maybe_unserialize(&PhpValue::Str(raw.as_bytes().to_vec())) {
        PhpValue::Str(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        _ => String::new(),
    }
}

/// What `wp_admin_save_all_settings()` answers.
enum Saved {
    /// `true`: saved; the request's settings errors (`get_settings_errors()`).
    Done(Vec<SettingsError>),
    /// `admin_settings_errors`: a value was refused while saving (the others were saved); its message, tags stripped.
    Errors {
        message: String,
        errors: Vec<SettingsError>,
    },
    /// Refused before anything was written: `rest_invalid_param` with the refused names in `params`, or
    /// `admin_options_page_not_allowed`.
    Refused {
        code: &'static str,
        message: String,
        status: u16,
        params: Option<Value>,
    },
}

/// `wp_admin_save_all_settings( $changed )` after its `_wp_admin_settings_page_load()` (the pipeline's): the rows that
/// can be changed (the table's first read); each changed name must be one, unpadded, and each value a string, else
/// nothing is written; the `options` page must be in the classic allowed list; then `_wp_update_options_page( 'options',
/// $names, $changed, unregistered: false, absent_unchanged: true )`, so only the changed rows are written.
fn save_all(
    p: &SettingsPorts,
    user: Option<u64>,
    changed: &[(String, Value)],
) -> Result<Saved, AdminError> {
    let (Some(rows), Some(allowed), Some(errors)) = (&p.rows, &p.allowed, &p.errors) else {
        return Err(unavailable());
    };
    let rows = shown_rows(p, rows.as_ref())?;
    let names: Vec<String> = editable(&rows).into_iter().map(str::to_owned).collect();

    let translate = |text: &str| p.shell.helpers.translate(text);
    let mut invalid: Vec<(&str, String)> = Vec::new();
    for (name, value) in changed {
        // `_wp_update_options_page()` trims the names it saves but not the keys of the values: a padded name would be
        // skipped.
        if !names.contains(name) || php_trim(name) != name {
            invalid.push((
                name,
                translate("This setting cannot be changed on this screen."),
            ));
        } else if !matches!(value, Value::String(_)) {
            let message = translate("%1$s is not of type %2$s.")
                .replacen("%1$s", name, 1)
                .replacen("%2$s", "string", 1);
            invalid.push((name, message));
        }
    }
    if !invalid.is_empty() {
        let list: Vec<&str> = invalid.iter().map(|(name, _)| *name).collect();
        return Ok(Saved::Refused {
            code: "rest_invalid_param",
            message: translate("Invalid parameter(s): %s").replacen("%s", &list.join(", "), 1),
            status: 400,
            params: Some(Value::map(
                invalid
                    .iter()
                    .map(|(name, why)| (*name, Value::from(why.as_str()))),
            )),
        });
    }

    let allowed_groups = checked(p, allowed.classic_allowed_options())?;
    if !allowed_groups.iter().any(|(group, _)| group == PAGE) {
        let message = translate(
            "<strong>Error:</strong> The %s options page is not in the allowed options list.",
        )
        .replacen("%s", "<code>options</code>", 1);
        return Ok(Saved::Refused {
            code: "admin_options_page_not_allowed",
            message: p.shell.helpers.strip_tags(&message),
            status: 403,
            params: None,
        });
    }

    let mut values: Vec<(String, HookValue)> = changed
        .iter()
        .map(|(name, value)| (name.clone(), hook_value(value)))
        .collect();
    let timezone_ids = || p.helpers.timezone_identifiers_list();
    let can_install_languages = || p.shell.identity.can(user, "install_languages", &[]);
    let settings = OptionsPageSettings {
        errors: errors.as_ref(),
        timezone_ids: &timezone_ids,
        can_install_languages: &can_install_languages,
        skipped: &p.skipped,
    };
    let errors = checked(
        p,
        update_options_page(
            &p.shell,
            &settings,
            PAGE,
            Some(&names),
            &mut values,
            OptionsPageArgs {
                unregistered: false,
                absent_unchanged: true,
            },
        ),
    )?;
    Ok(match errors.iter().find(|e| e.kind == "error") {
        Some(first) => Saved::Errors {
            message: p.shell.helpers.strip_tags(&first.message),
            errors,
        },
        None => Saved::Done(errors),
    })
}

/// See [`AllSettings::update`].
fn update_all(
    p: &SettingsPorts,
    call: &AdminCall,
    values: &SubmittedValues,
) -> Result<AdminReply, AdminError> {
    let (errors, failure) = match save_all(p, call.user, &values.values)? {
        Saved::Refused {
            code,
            message,
            status,
            params,
        } => {
            let mut data = vec![("status", Value::Int(i64::from(status)))];
            data.extend(params.map(|params| ("params", params)));
            return Ok(error_body_reply(status, code, message, Value::map(data)));
        }
        Saved::Done(errors) => (errors, None),
        Saved::Errors { message, errors } => (errors, Some(message)),
    };

    // The fresh rows are read once: the errors are matched to the rows they give.
    p.shell.menu.entries(call.user)?;
    let rows = match &p.rows {
        Some(rows) => shown_rows(p, rows.as_ref())?,
        None => return Err(unavailable()),
    };
    let names = editable(&rows);
    let items = prepare_errors(p, &errors, |e| {
        Ok(names
            .contains(&e.setting.as_str())
            .then(|| e.setting.clone()))
    })?;
    let mut settings = body(&rows);

    if let Some(message) = failure {
        return Ok(error_body_reply(
            400,
            "admin_settings_errors",
            message,
            Value::map([
                ("status", Value::Int(400)),
                (
                    "errors",
                    Value::List(items.iter().map(|item| item.to_value()).collect()),
                ),
                ("settings", Value::Map(settings)),
            ]),
        ));
    }
    let notices = items.iter().map(|item| item.notice.to_value()).collect();
    settings.insert("notices".into(), Value::List(notices));
    Ok(AdminReply::ok(Value::Map(settings)))
}

/// 501: the `settings` area (the options table) is not bound.
fn unavailable() -> AdminError {
    AdminError::Unavailable {
        area: "settings".into(),
    }
}
