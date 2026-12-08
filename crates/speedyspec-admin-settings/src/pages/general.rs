//! `settings/general` (Strategy): the reference's `WP_REST_Admin_General_Settings_Controller` over
//! `wp-includes/admin/settings-general.php` (`wp_admin_get_general_settings()` and its helpers).
//!
//! The areas it reads through are optional (Service Locator): the editable roles (`users`), the installed languages
//! and the available translations (`i18n`), the site icon (`media`) and the network's name (`sites`). An unbound one
//! leaves its part empty and is listed in `unavailable`.

use indexmap::IndexMap;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::failed;
use speedyspec_admin_shell::{SettingsError, ShellFailure};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_i18n_contracts::AvailableTranslation;
use speedyspec_wp_options_contracts::php_empty;

use super::general_preview::{
    Preview, PreviewArgs, invalid_timezone_object, preview, timezone_value,
};
use super::{helpers_ok, option, php_float, php_int, text, unavailable_area, with_unavailable};
use crate::legacy_args::php_text;
use crate::save::checked;
use crate::{
    ArgKind, ArgSchema, SettingsPage, SettingsPorts, SubmittedValues, capture_settings_sections,
    save_settings_page, shown_choice, unshown_checkboxes,
};

/// The General Settings screen.
pub struct GeneralSettings;

/// `wp_admin_general_settings_fields()` on a single site, in screen order.
const FIELDS: [&str; 14] = [
    "blogname",
    "blogdescription",
    "site_icon",
    "siteurl",
    "home",
    "new_admin_email",
    "users_can_register",
    "default_role",
    "WPLANG",
    "timezone_string",
    "gmt_offset",
    "date_format",
    "time_format",
    "start_of_week",
];

/// `wp_admin_general_settings_network_fields()`: the fields a network does not have.
const NETWORK_FIELDS: [&str; 4] = ["siteurl", "home", "users_can_register", "default_role"];

/// The custom formats the classic form posts beside `date_format` and `time_format`: a save takes them (they are not
/// read back), so `_wp_update_options_page()` stores the custom format when its radio (`\c\u\s\t\o\m`) is chosen.
const CUSTOM_FORMATS: [&str; 2] = ["date_format_custom", "time_format_custom"];

/// The message of the invalid timezone error of `_wp_update_options_page()`.
pub(crate) const INVALID_TIMEZONE: &str =
    "The timezone you have entered is not valid. Please select a valid timezone.";

const fn string(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::String, description)
}

const fn format(description: &'static str) -> ArgSchema {
    ArgSchema {
        max_length: Some(100),
        ..string(description)
    }
}

/// `get_value_properties()`, then the custom formats.
const VALUE_PROPERTIES: [(&str, ArgSchema); 16] = [
    ("blogname", string("Site title.")),
    ("blogdescription", string("Site tagline.")),
    (
        "site_icon",
        ArgSchema {
            minimum: Some(0),
            ..ArgSchema::of(ArgKind::Integer, "Attachment ID of the site icon.")
        },
    ),
    ("siteurl", string("WordPress address (URL).")),
    ("home", string("Site address (URL).")),
    (
        "new_admin_email",
        string("New administration email address; it takes effect once confirmed."),
    ),
    (
        "users_can_register",
        ArgSchema::of(ArgKind::Boolean, "Whether anyone can register."),
    ),
    ("default_role", string("Default role of new users.")),
    (
        "WPLANG",
        string("Site language: a locale, or empty for English (United States)."),
    ),
    (
        "timezone_string",
        string("Timezone: a timezone identifier or a manual offset such as UTC+2."),
    ),
    (
        "gmt_offset",
        ArgSchema::of(ArgKind::Number, "Offset from UTC in hours."),
    ),
    ("date_format", format("Date format.")),
    ("time_format", format("Time format.")),
    (
        "start_of_week",
        ArgSchema {
            minimum: Some(0),
            maximum: Some(6),
            ..ArgSchema::of(ArgKind::Integer, "First day of the week, 0 for Sunday.")
        },
    ),
    (
        "date_format_custom",
        format("Custom date format, saved when the date format is \\c\\u\\s\\t\\o\\m."),
    ),
    (
        "time_format_custom",
        format("Custom time format, saved when the time format is \\c\\u\\s\\t\\o\\m."),
    ),
];

impl SettingsPage for GeneralSettings {
    fn page(&self) -> &'static str {
        "general"
    }

    /// `wp_admin_general_settings_fields()`: without the network fields on a network.
    fn fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(fields(p))
    }

    fn unavailable_fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        let fields = fields(p);
        Ok(NETWORK_FIELDS
            .into_iter()
            .filter(|field| !fields.contains(field))
            .collect())
    }

    /// General's only checkbox posts `1`.
    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        &[]
    }

    fn value_properties(&self) -> &'static [(&'static str, ArgSchema)] {
        &VALUE_PROPERTIES
    }

    fn extra_values(&self) -> &'static [&'static str] {
        &CUSTOM_FORMATS
    }

    fn settings(
        &self,
        p: &SettingsPorts,
        user: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        general_settings(self, p, user)
    }

    /// `wp_admin_save_settings_page( 'general', … )`, the custom formats passed on beside the fields (the pipeline
    /// loaded the menu already).
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        let mut fields = fields(p);
        fields.extend(CUSTOM_FORMATS);
        save_settings_page(p, self.page(), &fields, values, self.checkbox_values())
    }

    /// The default, and the invalid timezone error of `_wp_update_options_page()`, which is about the timezone.
    fn field_for_error(
        &self,
        p: &SettingsPorts,
        e: &SettingsError,
    ) -> Result<Option<String>, AdminError> {
        if fields(p).contains(&e.setting.as_str()) {
            return Ok(Some(e.setting.clone()));
        }
        Ok(
            (e.setting == "general" && e.message == p.shell.helpers.translate(INVALID_TIMEZONE))
                .then(|| "timezone_string".to_owned()),
        )
    }
}

/// `wp_admin_general_settings_fields()`: without the network fields on a network (no read, so it cannot fail).
fn fields(p: &SettingsPorts) -> Vec<&'static str> {
    FIELDS
        .into_iter()
        .filter(|field| !p.shell.multisite || !NETWORK_FIELDS.contains(field))
        .collect()
}

/// `wp_admin_get_general_settings()`.
fn general_settings(
    page: &GeneralSettings,
    p: &SettingsPorts,
    user: Option<u64>,
) -> Result<IndexMap<String, Value>, AdminError> {
    let mut unavailable = Vec::new();
    // `_wp_admin_general_settings_load()`: the menu, which fires `admin_init` once per request.
    p.shell.menu.entries(user)?;

    let fields = fields(p);
    let new_admin_email = option(p, "new_admin_email")?;
    let languages = languages(p, user, &mut unavailable)?;

    let decoded = |name: &str| -> Result<Value, AdminError> {
        let stored = text(&option(p, name)?);
        Ok(Value::String(p.shell.helpers.html_entity_decode(&stored)))
    };
    let mut values: Vec<(&str, Value)> = vec![
        ("blogname", decoded("blogname")?),
        ("blogdescription", decoded("blogdescription")?),
    ];
    let (site_icon, icon_unbound) = site_icon(p)?;
    values.push(("site_icon", site_icon));
    values.push(("siteurl", Value::String(text(&option(p, "siteurl")?))));
    values.push(("home", Value::String(text(&option(p, "home")?))));
    values.push((
        "new_admin_email",
        Value::String(text(&option(p, "admin_email")?)),
    ));
    let pending =
        if php_empty(&new_admin_email) || same(&option(p, "admin_email")?, &new_admin_email) {
            String::new()
        } else {
            text(&new_admin_email)
        };
    values.push(("pending_admin_email", Value::String(pending)));
    values.push((
        "users_can_register",
        Value::Bool(text(&option(p, "users_can_register")?) == "1"),
    ));
    values.push((
        "default_role",
        Value::String(text(&option(p, "default_role")?)),
    ));
    values.push(("WPLANG", Value::String(language_value(p)?)));
    values.push(("timezone_string", Value::String(timezone_value(p)?)));
    values.push((
        "gmt_offset",
        Value::Float(php_float(&option(p, "gmt_offset")?)),
    ));
    values.push((
        "date_format",
        Value::String(text(&option(p, "date_format")?)),
    ));
    values.push((
        "time_format",
        Value::String(text(&option(p, "time_format")?)),
    ));
    values.push((
        "start_of_week",
        Value::Int(php_int(&option(p, "start_of_week")?)),
    ));
    helpers_ok(p)?;

    // The site icon is chosen from the media library, so only users who may upload files have the field.
    let shows_icon = p.shell.identity.can(user, "upload_files", &[]);
    if shows_icon && icon_unbound {
        unavailable_area(&mut unavailable, "media");
    }
    let mut data: IndexMap<String, Value> = values
        .into_iter()
        .filter(|(name, _)| *name != "site_icon" || shows_icon)
        .filter(|(name, _)| *name == "pending_admin_email" || fields.contains(name))
        .map(|(name, value)| (name.to_owned(), value))
        .collect();

    let mut unshown = unshown_checkboxes(p, &["users_can_register"], &fields);

    let selected_zone = data
        .get("timezone_string")
        .map(php_text)
        .unwrap_or_default();
    let mut choices: IndexMap<String, Value> = IndexMap::new();
    choices.insert("languages".into(), Value::List(languages.languages));
    choices.insert("languagesComplete".into(), Value::Bool(languages.complete));
    choices.insert("languageSelector".into(), Value::Bool(languages.shown));
    choices.insert("timezones".into(), timezones(p, &selected_zone));
    let translate = |text: &str| p.shell.helpers.translate(text);
    let date_formats = vec![
        translate("F j, Y"),
        "Y-m-d".into(),
        "m/d/Y".into(),
        "d/m/Y".into(),
        "d.m.Y".into(),
    ];
    choices.insert(
        "dateFormats".into(),
        format_choices(p, "date_formats", date_formats)?,
    );
    let time_formats = vec![translate("g:i a"), "g:i A".into(), "H:i".into()];
    choices.insert(
        "timeFormats".into(),
        format_choices(p, "time_formats", time_formats)?,
    );
    let weekdays = (0..=6)
        .map(|day| {
            Value::map([
                ("value", Value::Int(day)),
                ("label", Value::from(p.helpers.weekday(day))),
            ])
        })
        .collect();
    choices.insert("weekdays".into(), Value::List(weekdays));
    if fields.contains(&"default_role") {
        let roles = roles(p, &mut unavailable)?;
        choices.shift_insert(0, "roles".into(), Value::List(roles));
    }
    helpers_ok(p)?;

    // A select over a stored value that is not a choice shows, and a classic save posts, its first choice.
    for (field, list) in [("default_role", "roles"), ("start_of_week", "weekdays")] {
        let Some(value) = data.get(field) else {
            continue;
        };
        let list = match choices.get(list) {
            Some(Value::List(items)) => items.as_slice(),
            _ => &[],
        };
        let shown = shown_choice(value, list, None);
        data.insert(field.into(), shown.value);
        if shown.unshown {
            unshown.push(field.into());
        }
    }

    data.insert(
        "unshown".into(),
        Value::List(unshown.into_iter().map(Value::String).collect()),
    );
    data.insert("choices".into(), Value::Map(choices));
    let texts = match preview(p, &PreviewArgs::default())? {
        Preview::Texts(texts) => Value::Map(texts),
        // The reference keeps the `WP_Error` the preview returns, which the response gives as its public properties.
        Preview::InvalidTimezone => invalid_timezone_object(p),
    };
    data.insert("preview".into(), texts);
    data.insert("locked".into(), locked(p));
    data.insert("multisite".into(), Value::Bool(p.shell.multisite));
    if p.shell.multisite {
        // The sample tagline names the network.
        let name = match &p.shell.sites {
            Some(sites) => sites.network_name().unwrap_or_default(),
            None => {
                unavailable_area(&mut unavailable, "sites");
                String::new()
            }
        };
        let name = p.shell.helpers.html_entity_decode(&name);
        data.insert("networkName".into(), Value::String(name));
    }
    let (sections, areas) = capture_settings_sections(p, page.page(), &["default"], &[]);
    data.insert("legacySections".into(), sections.to_value());
    unavailable.extend(areas);
    Ok(with_unavailable(data, &unavailable))
}

/// `$a === $b` for option values.
fn same(a: &HookValue, b: &HookValue) -> bool {
    match (&*a.read(), &*b.read()) {
        (HookValue::Null, HookValue::Null) => true,
        (HookValue::Bool(x), HookValue::Bool(y)) => x == y,
        (HookValue::Int(x), HookValue::Int(y)) => x == y,
        (HookValue::Float(x), HookValue::Float(y)) => x == y,
        (
            x @ (HookValue::Str(_) | HookValue::Bytes(_)),
            y @ (HookValue::Str(_) | HookValue::Bytes(_)),
        ) => text(x) == text(y),
        (x @ HookValue::Array(_), y @ HookValue::Array(_)) => format!("{x:?}") == format!("{y:?}"),
        _ => false,
    }
}

/// `wp_admin_general_settings_site_icon()`: `{id,url,alt}`, and whether the `media` area is unbound (listed whenever
/// the field is shown; nothing is called for id 0 either way).
fn site_icon(p: &SettingsPorts) -> Result<(Value, bool), AdminError> {
    let id = php_int(&option(p, "site_icon")?);
    let (url, alt) = match (&p.site_icons, id) {
        (Some(icons), id) if id != 0 => (
            icons.icon_url(64).unwrap_or_default(),
            icons.alt(id.max(0) as u64),
        ),
        _ => (String::new(), String::new()),
    };
    let unbound = p.site_icons.is_none();
    let icon = Value::map([
        ("id", Value::Int(id)),
        ("url", Value::String(url)),
        ("alt", Value::String(alt)),
    ]);
    Ok((icon, unbound))
}

/// `wp_admin_general_settings_languages()`.
struct Languages {
    languages: Vec<Value>,
    /// False when available translations should be listed but could not be retrieved.
    complete: bool,
    /// Whether the classic screen shows the selector.
    shown: bool,
}

/// Whether the filesystem allows installing a language pack (`wp_can_install_language_pack()`): never yet, phase 8
/// adds `LanguagePacks`.
fn can_install_language_packs() -> bool {
    false
}

/// `get_available_languages()`, plus a `WPLANG` constant that is not among them (single site only); `None` with the
/// `i18n` area unbound.
fn installed_languages(
    p: &SettingsPorts,
    unavailable: &mut Vec<&'static str>,
) -> Result<Option<Vec<String>>, AdminError> {
    let Some(locales) = &p.locales else {
        unavailable_area(unavailable, "i18n");
        return Ok(None);
    };
    let mut installed: Vec<String> = match checked(p, locales.available_languages())? {
        PhpValue::Array(items) => items
            .into_iter()
            .filter_map(|(_, locale)| match locale {
                PhpValue::Str(bytes) => Some(String::from_utf8_lossy(&bytes).into_owned()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    if !p.shell.multisite
        && let Some(constant) = p.helpers.constant("WPLANG")
    {
        let wplang = text(&constant);
        if !wplang.is_empty() && wplang != "en_US" && !installed.contains(&wplang) {
            installed.push(wplang);
        }
    }
    Ok(Some(installed))
}

/// `wp_admin_general_settings_languages()`: English (United States), the installed languages, and the available
/// translations for a user who may install them. With the installed languages unknown (`i18n` unbound), no language.
fn languages(
    p: &SettingsPorts,
    user: Option<u64>,
    unavailable: &mut Vec<&'static str>,
) -> Result<Languages, AdminError> {
    let installed = installed_languages(p, unavailable)?;
    let available: Vec<AvailableTranslation> = match &p.translations {
        Some(translations) => translations.available_translations(),
        None => {
            unavailable_area(unavailable, "i18n");
            Vec::new()
        }
    };
    let can_install =
        p.shell.identity.can(user, "install_languages", &[]) && can_install_language_packs();
    let complete = !(can_install && available.is_empty());
    let Some(installed) = installed else {
        return Ok(Languages {
            languages: Vec::new(),
            complete,
            // No language to choose from.
            shown: false,
        });
    };

    let choice = |value: &str, label: &str, lang: &str, installed: bool| {
        Value::map([
            ("value", Value::from(value)),
            ("label", Value::from(label)),
            ("lang", Value::from(lang)),
            ("installed", Value::Bool(installed)),
        ])
    };
    let iso = |t: &AvailableTranslation| t.iso.first().cloned().unwrap_or_default();
    let mut translations = available.clone();
    let mut languages = vec![choice("", "English (United States)", "en", true)];
    for locale in &installed {
        match translations.iter().position(|t| &t.language == locale) {
            Some(index) => {
                let t = translations.remove(index);
                languages.push(choice(&t.language, &t.native_name, &iso(&t), true));
            }
            None => languages.push(choice(locale, locale, "", true)),
        }
    }
    if can_install {
        for t in &translations {
            languages.push(choice(&t.language, &t.native_name, &iso(t), false));
        }
    }
    Ok(Languages {
        languages,
        complete,
        shown: !installed.is_empty() || !available.is_empty(),
    })
}

/// `wp_admin_general_settings_language_value()`: the site locale when it is installed, otherwise empty. With the
/// installed languages unknown (`i18n` unbound), the site locale (`en_US` as empty), so a save that posts it back
/// keeps the site language, as `default_role` keeps its stored value without the `users` area.
fn language_value(p: &SettingsPorts) -> Result<String, AdminError> {
    let mut ignored = Vec::new();
    let Some(languages) = installed_languages(p, &mut ignored)? else {
        let locale = p.helpers.get_locale();
        return Ok(if locale == "en_US" {
            String::new()
        } else {
            locale
        });
    };
    let locale = p.helpers.get_locale();
    Ok(if languages.contains(&locale) {
        locale
    } else {
        String::new()
    })
}

/// `wp_admin_general_settings_timezones( $selected )`: the selector's groups, after the selected zone when it is a
/// deprecated but valid one.
fn timezones(p: &SettingsPorts, selected: &str) -> Value {
    let option = |value: &str, label: &str| {
        Value::map([("value", Value::from(value)), ("label", Value::from(label))])
    };
    let group = |name: &str, options: Vec<Value>| {
        Value::map([
            ("group", Value::from(name)),
            ("options", Value::List(options)),
        ])
    };
    let mut groups: Vec<Value> = p
        .helpers
        .timezone_choices()
        .into_iter()
        .map(|choice| {
            let options = choice
                .options
                .iter()
                .map(|(value, label)| option(value, label))
                .collect();
            group(&choice.group, options)
        })
        .collect();
    let selected = selected.to_owned();
    if !p
        .helpers
        .canonical_timezone_identifiers()
        .contains(&selected)
        && p.helpers.timezone_identifiers_list().contains(&selected)
    {
        groups.insert(0, group("", vec![option(&selected, &selected)]));
    }
    Value::List(groups)
}

/// `_wp_admin_general_settings_format_choices( array_unique( apply_filters( $hook, $defaults ) ) )`: each string
/// format with its example (`date_i18n()`). A filter that does not answer an array is the `TypeError`
/// `array_unique()` throws.
fn format_choices(
    p: &SettingsPorts,
    hook: &str,
    defaults: Vec<String>,
) -> Result<Value, AdminError> {
    let defaults = Value::List(defaults.into_iter().map(Value::String).collect());
    let formats = p
        .shell
        .hooks
        .apply_filters(hook, &[defaults])
        .map_err(|failure| failed(&p.shell, failure))?;
    let formats = match formats {
        Value::List(items) => items,
        Value::Map(entries) => entries.into_values().collect(),
        _ => {
            let detail = "array_unique(): Argument #1 ($array) must be of type array".to_owned();
            return Err(failed(&p.shell, ShellFailure::Thrown { detail }));
        }
    };
    // `array_unique()`: the first of the formats equal as strings.
    let mut seen: Vec<String> = Vec::new();
    let mut choices = Vec::new();
    for format in formats {
        let key = php_text(&format);
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        if let Value::String(format) = format {
            let example = p.helpers.date_i18n(&format, false);
            choices.push(Value::map([
                ("value", Value::String(format)),
                ("example", Value::String(example)),
            ]));
        }
    }
    Ok(Value::List(choices))
}

/// `wp_admin_general_settings_roles()`: the editable roles in reverse order, without those of the
/// `default_role_dropdown_excluded_roles` filter unless one is the default role. With the `users` area unbound,
/// nothing is called and there is no role.
fn roles(p: &SettingsPorts, unavailable: &mut Vec<&'static str>) -> Result<Vec<Value>, AdminError> {
    let Some(writes) = &p.user_writes else {
        unavailable_area(unavailable, "users");
        return Ok(Vec::new());
    };
    let excluded = p
        .shell
        .hooks
        .apply_filters(
            "default_role_dropdown_excluded_roles",
            &[Value::List(vec![
                Value::from("administrator"),
                Value::from("editor"),
            ])],
        )
        .map_err(|failure| failed(&p.shell, failure))?;
    // `(array)`.
    let excluded = match excluded {
        Value::List(items) => items,
        Value::Map(entries) => entries.into_values().collect(),
        Value::Null => Vec::new(),
        scalar => vec![scalar],
    };
    let selected = option(p, "default_role")?;
    let roles = match checked(p, writes.editable_roles())? {
        HookValue::Array(roles) => roles,
        _ => {
            let detail = "array_reverse(): Argument #1 ($array) must be of type array".to_owned();
            return Err(failed(&p.shell, ShellFailure::Thrown { detail }));
        }
    };
    let mut choices = Vec::new();
    for (key, details) in roles.iter().rev() {
        let role = match key {
            Key::Int(i) => i.to_string(),
            Key::Str(s) => s.clone(),
        };
        // `in_array( $role, $excluded_roles, true ) && $role !== $selected`.
        let role_value = match key {
            Key::Int(i) => Value::Int(*i),
            Key::Str(s) => Value::String(s.clone()),
        };
        let is_selected = matches!((key, &*selected.read()), (Key::Str(s), HookValue::Str(v)) if s == v)
            || matches!((key, &*selected.read()), (Key::Int(i), HookValue::Int(v)) if i == v);
        if excluded.contains(&role_value) && !is_selected {
            continue;
        }
        let name = match &*details.read() {
            HookValue::Array(entries) => entries
                .iter()
                .find(|(k, _)| *k == Key::Str("name".into()))
                .map(|(_, name)| text(name))
                .unwrap_or_default(),
            _ => String::new(),
        };
        choices.push(Value::map([
            ("value", Value::String(role)),
            ("label", Value::from(p.helpers.translate_user_role(&name))),
        ]));
    }
    Ok(choices)
}

/// `wp_admin_general_settings_locked_fields()`: on a single site, `siteurl` under `WP_SITEURL` and `home` under
/// `WP_HOME`.
fn locked(p: &SettingsPorts) -> Value {
    let mut locked = Vec::new();
    if !p.shell.multisite {
        if p.helpers.constant("WP_SITEURL").is_some() {
            locked.push(Value::from("siteurl"));
        }
        if p.helpers.constant("WP_HOME").is_some() {
            locked.push(Value::from("home"));
        }
    }
    Value::List(locked)
}
