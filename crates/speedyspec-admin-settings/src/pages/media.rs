//! `settings/media` (Strategy): the reference's `WP_REST_Admin_Media_Settings_Controller` over
//! `wp-includes/admin/settings-media.php` (`wp_admin_get_media_settings()` and its helpers).
//!
//! The screen reads options only; the sections plugins add (`legacySections`) are read through the optional `settings`
//! area, listed in `unavailable` when it is unbound.

use indexmap::IndexMap;
use speedyspec_admin::Restore;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::SettingsError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_empty;

use super::{SaveState, option, php_int, text, with_unavailable};
use crate::legacy_args::ArgPattern;
use crate::{
    ArgKind, ArgSchema, LegacySections, SettingsPage, SettingsPorts, SubmittedValues,
    capture_settings_sections, save_settings_page, unshown_checkboxes,
};

/// The Media Settings screen. While a save runs it keeps whether the upload paths are editable, computed once for the
/// save's checks (the reference's `update_item()` reads its fields once).
#[derive(Default)]
pub struct MediaSettings {
    saving: SaveState<bool>,
}

/// `wp_admin_media_settings_fields()` before the network and lock conditions, in screen order.
const FIELDS: [&str; 10] = [
    "thumbnail_size_w",
    "thumbnail_size_h",
    "thumbnail_crop",
    "medium_size_w",
    "medium_size_h",
    "large_size_w",
    "large_size_h",
    "upload_path",
    "upload_url_path",
    "uploads_use_yearmonth_folders",
];

/// `wp_admin_media_settings_network_fields()`: the fields a network does not have.
const NETWORK_FIELDS: [&str; 3] = [
    "upload_path",
    "upload_url_path",
    "uploads_use_yearmonth_folders",
];

/// The upload paths, locked on a single site while they have their default values.
const LOCKED_FIELDS: [&str; 2] = ["upload_path", "upload_url_path"];

/// `wp_admin_media_settings_checkbox_values()`: both post `1`, and nothing when unchecked.
const CHECKBOXES: [(&str, &str, Option<&str>); 2] = [
    ("thumbnail_crop", "1", None),
    ("uploads_use_yearmonth_folders", "1", None),
];

/// An image size: a whole number, or the empty value of a cleared input (saved as 0).
const fn size(description: &'static str) -> ArgSchema {
    ArgSchema {
        pattern: Some(ArgPattern::Empty),
        ..ArgSchema::of(ArgKind::IntegerOrString, description)
    }
}

const fn checkbox(description: &'static str) -> ArgSchema {
    ArgSchema::of(ArgKind::Boolean, description)
}

/// `get_value_properties()`.
const VALUE_PROPERTIES: [(&str, ArgSchema); 10] = [
    (
        "thumbnail_size_w",
        size("Width of the thumbnail size in pixels."),
    ),
    (
        "thumbnail_size_h",
        size("Height of the thumbnail size in pixels."),
    ),
    (
        "thumbnail_crop",
        checkbox("Whether thumbnails are cropped to the exact dimensions."),
    ),
    (
        "medium_size_w",
        size("Maximum width of the medium size in pixels."),
    ),
    (
        "medium_size_h",
        size("Maximum height of the medium size in pixels."),
    ),
    (
        "large_size_w",
        size("Maximum width of the large size in pixels."),
    ),
    (
        "large_size_h",
        size("Maximum height of the large size in pixels."),
    ),
    (
        "upload_path",
        ArgSchema::of(
            ArgKind::String,
            "Folder uploads are stored in. Only on a single site whose upload paths are not the defaults.",
        ),
    ),
    (
        "upload_url_path",
        ArgSchema::of(
            ArgKind::String,
            "Full URL path to uploaded files. Only on a single site whose upload paths are not the defaults.",
        ),
    ),
    (
        "uploads_use_yearmonth_folders",
        checkbox(
            "Whether uploads are organized into month- and year-based folders. Not on a network.",
        ),
    ),
];

impl SettingsPage for MediaSettings {
    fn page(&self) -> &'static str {
        "media"
    }

    /// `wp_admin_media_settings_fields()`: the save's condition while a save runs, else read here (a plugin failure in
    /// an upload path's filters is the caller's).
    fn fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        let editable = match self.saving.get() {
            Some(editable) => editable,
            None => editable(p)?,
        };
        Ok(fields(p, editable))
    }

    /// On a network, the network fields; a locked upload path on a single site is not refused (it is ignored, as the
    /// classic screen ignores it).
    fn unavailable_fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        if !p.shell.multisite {
            return Ok(Vec::new());
        }
        let fields = self.fields(p)?;
        Ok(NETWORK_FIELDS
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

    /// `update_item()`'s `get_fields()`: the upload paths' condition, once for the save's checks.
    fn begin_save(&self, p: &SettingsPorts) -> Result<Option<Box<dyn Restore>>, AdminError> {
        Ok(Some(self.saving.begin(editable(p)?)))
    }

    fn settings(
        &self,
        p: &SettingsPorts,
        user: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        media_settings(self, p, user)
    }

    /// `wp_admin_save_settings_page( 'media', wp_admin_media_settings_fields(), … )` (the pipeline loaded the menu
    /// already), the fields read again as the reference reads them: a locked upload path is not a field, so it is not
    /// saved.
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        let fields = fields(p, editable(p)?);
        save_settings_page(p, self.page(), &fields, values, self.checkbox_values())
    }
}

/// `wp_admin_media_settings_upload_paths_editable()` on a single site: the upload URL path is set, or the upload folder
/// is set and not `wp-content/uploads`.
fn upload_paths_editable(p: &SettingsPorts) -> Result<bool, AdminError> {
    if !php_empty(&option(p, "upload_url_path")?) {
        return Ok(true);
    }
    let upload_path = option(p, "upload_path")?;
    if php_empty(&upload_path) {
        return Ok(false);
    }
    // `'wp-content/uploads' !== get_option( 'upload_path' )`, read again as the reference reads it.
    let again = option(p, "upload_path")?;
    Ok(!matches!(&*again.read(), HookValue::Str(path) if path == "wp-content/uploads"))
}

/// Whether the upload paths are editable on this site: never on a network.
fn editable(p: &SettingsPorts) -> Result<bool, AdminError> {
    Ok(!p.shell.multisite && upload_paths_editable(p)?)
}

/// The fields, given whether the upload paths are editable (never on a network).
fn fields(p: &SettingsPorts, editable: bool) -> Vec<&'static str> {
    FIELDS
        .into_iter()
        .filter(|field| {
            if p.shell.multisite {
                !NETWORK_FIELDS.contains(field)
            } else {
                editable || !LOCKED_FIELDS.contains(field)
            }
        })
        .collect()
}

/// `wp_admin_media_settings_table_sections()`: no Uploading Files table on a network.
fn table_sections(p: &SettingsPorts) -> &'static [&'static str] {
    if p.shell.multisite {
        &["default", "embeds"]
    } else {
        &["default", "embeds", "uploads"]
    }
}

/// `wp_admin_get_media_settings()`.
fn media_settings(
    page: &MediaSettings,
    p: &SettingsPorts,
    user: Option<u64>,
) -> Result<IndexMap<String, Value>, AdminError> {
    // `_wp_admin_settings_page_load()`: the menu, which fires `admin_init` once per request.
    p.shell.menu.entries(user)?;

    let fields = fields(p, editable(p)?);

    let mut values: Vec<(&str, Value)> = Vec::with_capacity(FIELDS.len());
    for name in FIELDS {
        let stored = option(p, name)?;
        let value = match name {
            "thumbnail_crop" | "uploads_use_yearmonth_folders" => Value::Bool(text(&stored) == "1"),
            "upload_path" | "upload_url_path" => Value::String(text(&stored)),
            _ => Value::Int(php_int(&stored)),
        };
        values.push((name, value));
    }
    let mut data: IndexMap<String, Value> = values
        .into_iter()
        .filter(|(name, _)| fields.contains(name))
        .map(|(name, value)| (name.to_owned(), value))
        .collect();

    let checkboxes: Vec<&str> = CHECKBOXES.iter().map(|(name, _, _)| *name).collect();
    let unshown = unshown_checkboxes(p, &checkboxes, &fields);
    data.insert(
        "unshown".into(),
        Value::List(unshown.into_iter().map(Value::String).collect()),
    );
    data.insert(
        "flags".into(),
        Value::map([
            // The classic screen prints the Uploading Files table on a single site only.
            ("uploadsTable", Value::Bool(!p.shell.multisite)),
            // The classic help mentions the upload paths only when the screen shows them.
            ("uploadPaths", Value::Bool(editable(p)?)),
        ]),
    );
    // `wp_admin_media_settings_locked_fields()`.
    let locked = if p.shell.multisite || editable(p)? {
        Vec::new()
    } else {
        LOCKED_FIELDS.iter().map(|f| Value::from(*f)).collect()
    };
    data.insert("locked".into(), Value::List(locked));
    data.insert("multisite".into(), Value::Bool(p.shell.multisite));

    let (sections, areas) = capture_settings_sections(p, page.page(), table_sections(p), &[]);
    data.insert(
        "legacySections".into(),
        print_embeds_once(sections).to_value(),
    );
    Ok(with_unavailable(data, &areas))
}

/// `_wp_admin_media_settings_print_embeds_once()`: with a registered `embeds` section, the in-table copy of its fields
/// is dropped, so they are shown once, with the section, as the classic screen prints them.
fn print_embeds_once(mut captured: LegacySections) -> LegacySections {
    let is = |section: &Value, position: &str| {
        section.get("id") == Some(&Value::from("embeds"))
            && section.get("position") == Some(&Value::from(position))
    };
    if captured.sections.iter().any(|s| is(s, "section")) {
        captured.sections.retain(|s| !is(s, "form-table"));
    }
    captured
}
