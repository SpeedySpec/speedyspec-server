//! One settings screen (Strategy): its fields, its body and its save, as the reference's settings controller
//! subclasses give them.

use indexmap::IndexMap;
use speedyspec_admin::Restore;
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::SettingsError;
use speedyspec_operation_contracts::Value;

use crate::{ArgSchema, SettingsPorts};

/// A settings screen (`WP_REST_Admin_Settings_Controller`'s abstract methods).
pub trait SettingsPage {
    /// The option group, e.g. `general` (`options` for `settings/all`).
    fn page(&self) -> &'static str;

    /// `get_read_capability()`: who may read the screen.
    fn read_capability(&self, _p: &SettingsPorts) -> String {
        "manage_options".into()
    }

    /// `get_fields()`: the fields the site has, in screen order. A screen whose fields follow options or filters reads
    /// them, so a plugin failure there is the caller's failure.
    fn fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError>;

    /// `get_unavailable_fields()`: the fields the site does not have; a save that gives one is refused.
    fn unavailable_fields(&self, p: &SettingsPorts) -> Result<Vec<&'static str>, AdminError>;

    /// `get_checkbox_values()`: each checkbox's on-value and off-value (`None`: it posts nothing). A checkbox not
    /// listed posts `1` or nothing.
    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)];

    /// `get_value_properties()`: the schema of each argument a save checks (`rest_validate_value_from_schema()`) and
    /// sanitizes before anything else, by name. Default none.
    fn value_properties(&self) -> &'static [(&'static str, ArgSchema)] {
        &[]
    }

    /// The arguments of a save that are not fields but reach the save as the classic form posts them (General's
    /// custom formats). Default none.
    fn extra_values(&self) -> &'static [&'static str] {
        &[]
    }

    /// The start of a save, once the caller may save (the capability, the `settings` area) and before anything reads
    /// the fields: a screen whose fields follow options or filters computes their conditions here, once for the save
    /// (the reference's `update_item()`), until the guard drops at the end of the save. Default nothing.
    fn begin_save(&self, _p: &SettingsPorts) -> Result<Option<Box<dyn Restore>>, AdminError> {
        Ok(None)
    }

    /// `get_settings()`: the read body for `user` (the current user), in the reference's key order.
    fn settings(
        &self,
        p: &SettingsPorts,
        user: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError>;

    /// `save()`: saves `values`, answering the settings errors the save raised.
    fn save(
        &self,
        p: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError>;

    /// `get_field_for_error()`: the field of the screen `e` is about, by default its setting when that is a field.
    fn field_for_error(
        &self,
        p: &SettingsPorts,
        e: &SettingsError,
    ) -> Result<Option<String>, AdminError> {
        Ok(self
            .fields(p)?
            .contains(&e.setting.as_str())
            .then(|| e.setting.clone()))
    }
}

/// What a save gives the page.
#[derive(Clone, Debug, PartialEq)]
pub struct SubmittedValues {
    /// The fields given (present and not null), in screen order, then the page's extra values given, unslashed.
    pub values: Vec<(String, Value)>,
    /// The plugins' controls by option name, parsed as PHP parses a form (`None`: the request has no `legacy`).
    pub legacy: Option<IndexMap<String, Value>>,
    /// The option names of all the plugins' controls, unchecked ones included.
    pub legacy_names: Vec<String>,
    /// The user saving (`current_user_can()` in the save reads their capabilities).
    pub user: Option<u64>,
}
