//! The settings controller (Template Method): `WP_REST_Admin_Settings_Controller`'s permission checks, `get_item` and
//! `update_item`, over one [`SettingsPage`] Strategy. A save runs in the [`WritePipeline`]: authorize (the capability,
//! the `settings` area, the request's fields), the legacy bridge (`$_POST`), the classic environment (the menu and
//! `admin_init`), then the save and its answer.

use std::cell::RefCell;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{
    Restore, WritePipeline, WriteStage, WriteSteps, error_body_reply, error_reply,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, ScreenScope};
use speedyspec_admin_shell::SettingsError;
use speedyspec_admin_shell::errors::{InvalidParam, error, failed, invalid_param_details};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::php_string;
use speedyspec_wp_settings_contracts::{AllowedGroups, AllowedOptions};

use crate::kept::KeptAllowedOptions;
use crate::legacy_args::{
    SchemaError, hook_value, rest_list, sanitize_value, validate_legacy, validate_legacy_names,
    validate_value,
};
use crate::notices::{SettingsNotice, notice};
use crate::operations::route_hooks;
use crate::save::checked;
use crate::{
    ArgSchema, SettingsPage, SettingsPorts, SettingsPortsFactory, SubmittedValues,
    parse_legacy_names, parse_legacy_values,
};

/// The arguments every save declares with a schema; the page's value properties join them.
const DECLARED_ARGS: [&str; 2] = ["legacy", "legacyNames"];

/// The refusal of a read or a save the user may not do.
const FORBIDDEN: &str = "Sorry, you are not allowed to manage options for this site.";

/// One settings screen's routes: its page Strategy and the ports, built per request.
pub struct SettingsController {
    pub page: Rc<dyn SettingsPage>,
    pub ports: SettingsPortsFactory,
}

impl SettingsController {
    /// `get_item_permissions_check()` and `get_item()`: the screen's settings, for a user with its read capability.
    pub fn read(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = self
            .page
            .read_capability(&p, call.user)
            .and_then(|capability| {
                if p.shell.identity.can(call.user, &capability, &[]) {
                    self.page
                        .settings(&p, call.user)
                        .map(|settings| AdminReply::ok(Value::Map(settings)))
                } else {
                    Err(forbidden(&p, call))
                }
            });
        Ok(answer.unwrap_or_else(error_reply))
    }

    /// The arguments checked against their schema (`WP_REST_Request::sanitize_params()`, which the REST server runs
    /// before the permission check), then `update_item_permissions_check()` and `update_item()`, in the write
    /// pipeline.
    pub fn update(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let mut p = (self.ports)();
        // The classic list, read once per save: early on the fast path, kept for the save (Decorator).
        let kept = p
            .allowed
            .take()
            .map(|inner| Rc::new(KeptAllowedOptions::new(inner)));
        p.allowed = kept.clone().map(|kept| kept as Rc<dyn AllowedOptions>);
        let properties = self.page.value_properties();
        if let Some(refusal) = missing_args(&p, call, properties) {
            return Ok(refusal);
        }
        if let Some(refusal) = invalid_args(&p, call, properties, self.page.legacy_args()) {
            return Ok(refusal);
        }
        // The group's options' write hooks are learned while authorizing (`authorized_hooks`).
        let steps = WriteSteps {
            hooks: route_hooks(self.page.page()),
            classic: true,
            legacy: true,
        };
        let stage = SettingsStage {
            page: self.page.as_ref(),
            p: &p,
            kept,
            fields: RefCell::new(Vec::new()),
            submitted: RefCell::new(None),
            refusal: RefCell::new(None),
            hooks: RefCell::new(Vec::new()),
            save_state: RefCell::new(None),
        };
        let has_callbacks = |hook: &str| p.shell.helpers.has_action(hook);
        let reply = WritePipeline {
            steps: &steps,
            has_callbacks: &has_callbacks,
        }
        .run(&stage, call);
        Ok(stage.refusal.take().unwrap_or(reply))
    }

    /// What a save of this screen declares: the route's hooks, then the hooks `update_option()` fires for each field
    /// and each option of the screen's group ([`option_write_hooks`]: a callback there may read `$_POST`, so one
    /// keeps the bridge on); the classic environment and the legacy bridge. Reading the group runs the
    /// `allowed_options` filter; a failure is the read's failure.
    /// The screen's save conditions are computed for it ([`SettingsPage::begin_save`]) and ended after it.
    pub fn write_steps(&self, p: &SettingsPorts) -> Result<WriteSteps, AdminError> {
        let _save = self.page.begin_save(p)?;
        let fields = self.page.fields(p)?;
        let page = self.page.page();
        let groups = match &p.allowed {
            Some(allowed) => checked(p, allowed.classic_allowed_options())?,
            None => Vec::new(),
        };
        let mut hooks = route_hooks(page);
        hooks.extend(option_write_hooks(page, &fields, &groups));
        Ok(WriteSteps {
            hooks,
            classic: true,
            legacy: true,
        })
    }
}

/// The general hooks `update_option()` fires for any option: `pre_update_option`, `update_option`, `updated_option`,
/// and `add_option` and `added_option` when it adds the option.
const OPTION_WRITE_HOOKS: [&str; 5] = [
    "pre_update_option",
    "update_option",
    "updated_option",
    "add_option",
    "added_option",
];

/// The hooks a save's writes fire for `fields` (the names it may write) and every option of `page`'s group in
/// `groups`, each once: `sanitize_option_{option}`, `pre_update_option_{option}`, `update_option_{option}` and
/// `add_option_{option}` for each, then [`OPTION_WRITE_HOOKS`].
fn option_write_hooks(page: &str, fields: &[&str], groups: &AllowedGroups) -> Vec<String> {
    let group = groups
        .iter()
        .find(|(name, _)| name == page)
        .map(|(_, options)| options.as_slice())
        .unwrap_or_default();
    let mut hooks: Vec<String> = Vec::new();
    let options = fields
        .iter()
        .copied()
        .chain(group.iter().map(String::as_str));
    for option in options {
        let option = option.trim();
        for prefix in [
            "sanitize_option_",
            "pre_update_option_",
            "update_option_",
            "add_option_",
        ] {
            let hook = format!("{prefix}{option}");
            if !hooks.contains(&hook) {
                hooks.push(hook);
            }
        }
    }
    hooks.extend(OPTION_WRITE_HOOKS.iter().map(|hook| (*hook).to_owned()));
    hooks
}

/// `WP_REST_Request::sanitize_params()` over the arguments the route declares (`properties`, then `legacy` and
/// `legacyNames` when it takes them), in the request's order: 400 `rest_invalid_param` listing each refused one, or
/// `None`. A plugin failure in `wp_sprintf()`'s filters (an `enum` refusal) is answered as it failed.
pub(crate) fn invalid_args(
    p: &SettingsPorts,
    call: &AdminCall,
    properties: &[(&str, ArgSchema)],
    legacy: bool,
) -> Option<AdminReply> {
    let legacy: &[&str] = if legacy { &DECLARED_ARGS } else { &[] };
    let declared = properties
        .iter()
        .map(|(name, _)| *name)
        .chain(legacy.iter().copied())
        .collect::<Vec<_>>();
    // A plugin failure in `wp_sprintf()`: the arguments after it are not checked.
    let died = RefCell::new(None);
    let invalid = check_args(p, call, &declared, |name, value, translate| {
        if died.borrow().is_some() {
            return Ok(());
        }
        match properties.iter().find(|(property, _)| *property == name) {
            Some((_, schema)) => {
                let plural =
                    |single: &str, many: &str, n: i64| p.helpers.translate_plural(single, many, n);
                // Checked right after the plugin code it runs: once it died, nothing more runs.
                let sprintf = |format: &str, args: &[HookValue]| {
                    let text = p.helpers.wp_sprintf(format, args);
                    if let Some(failure) = p.shell.helpers.take_failure() {
                        *died.borrow_mut() = Some(failure);
                    }
                    text
                };
                validate_value(value, schema, name, translate, &plural, &sprintf)
            }
            None if name == "legacy" => validate_legacy(value, translate),
            None => validate_legacy_names(value, translate),
        }
    });
    if let Some(failure) = died.take() {
        return Some(error_reply(failed(&p.shell, failure)));
    }
    (!invalid.is_empty()).then(|| invalid_param_details(&p.shell, &invalid))
}

/// `WP_REST_Request::has_valid_params()`'s first check: 400 `rest_missing_callback_param` listing each `required`
/// argument of `properties` the request does not give (or gives as null), in the order the route declares them, or
/// `None`.
pub(crate) fn missing_args(
    p: &SettingsPorts,
    call: &AdminCall,
    properties: &[(&str, ArgSchema)],
) -> Option<AdminReply> {
    let missing: Vec<&str> = properties
        .iter()
        .filter(|(name, schema)| {
            schema.required && matches!(param(call, name), None | Some(Value::Null))
        })
        .map(|(name, _)| *name)
        .collect();
    if missing.is_empty() {
        return None;
    }
    let message = p
        .shell
        .helpers
        .translate("Missing parameter(s): %s")
        .replacen("%s", &missing.join(", "), 1);
    let params = Value::List(missing.iter().map(|name| Value::from(*name)).collect());
    Some(error_body_reply(
        400,
        "rest_missing_callback_param",
        message,
        Value::map([("status", Value::Int(400)), ("params", params)]),
    ))
}

/// Each of `declared` the request gives (the body's keys, then the query's, in order), checked by `check`: the refused
/// ones.
pub(crate) fn check_args(
    p: &SettingsPorts,
    call: &AdminCall,
    declared: &[&str],
    check: impl Fn(&str, &Value, &dyn Fn(&str) -> String) -> Result<(), SchemaError>,
) -> Vec<InvalidParam> {
    let translate = |text: &str| p.shell.helpers.translate(text);
    let body_keys = match &call.body {
        Value::Map(entries) => entries.keys().map(String::as_str).collect(),
        _ => Vec::new(),
    };
    let mut names: Vec<&str> = Vec::new();
    for key in body_keys
        .into_iter()
        .chain(call.query.keys().map(String::as_str))
    {
        if let Some(arg) = declared.iter().find(|arg| **arg == key)
            && !names.contains(arg)
        {
            names.push(arg);
        }
    }
    names
        .into_iter()
        .filter_map(|name| {
            let value = param(call, name)?;
            check(name, value, &translate).err().map(
                |SchemaError {
                     code,
                     message,
                     data,
                 }| InvalidParam {
                    name: name.to_owned(),
                    code: code.to_owned(),
                    message,
                    data,
                },
            )
        })
        .collect()
}

/// `rest_forbidden` with `rest_authorization_required_code()`: 401 signed out, 403 signed in.
pub(crate) fn forbidden(p: &SettingsPorts, call: &AdminCall) -> AdminError {
    forbidden_because(p, call, FORBIDDEN)
}

/// [`forbidden`] with the refusal `text` (untranslated).
pub(crate) fn forbidden_because(p: &SettingsPorts, call: &AdminCall, text: &str) -> AdminError {
    let status = if call.user.is_some() { 403 } else { 401 };
    error("rest_forbidden", p.shell.helpers.translate(text), status)
}

/// A save's steps (the pipeline's hooks). `authorize` reads the request once; a refusal with a body
/// `AdminError` cannot carry (`rest_invalid_param`'s `params`) is kept in `refusal`, which the controller answers.
struct SettingsStage<'a> {
    page: &'a dyn SettingsPage,
    p: &'a SettingsPorts,
    /// The `settings` area's allowed options, its classic list kept from the fast path's read for the save.
    kept: Option<Rc<KeptAllowedOptions>>,
    /// The page's fields, as the save's authorization read them: the bridge posts no `legacy` control by their names.
    fields: RefCell<Vec<&'static str>>,
    submitted: RefCell<Option<SubmittedValues>>,
    refusal: RefCell<Option<AdminReply>>,
    /// The save's hooks, its group's included, read once the caller may save.
    hooks: RefCell<Vec<String>>,
    /// What the page keeps for the save ([`SettingsPage::begin_save`]), until the stage drops with the save.
    save_state: RefCell<Option<Box<dyn Restore>>>,
}

impl SettingsStage<'_> {
    /// `update_item()`'s first steps: refuse the unavailable fields given, keep the fields given (of `available`) and
    /// not null (or the page's own values, [`SettingsPage::submitted_values`]), parse `legacy` and `legacyNames` (when
    /// the route takes them). With the names the save may write: `available`, or the page's values' names.
    fn submitted(
        &self,
        call: &AdminCall,
        available: &[&'static str],
        unavailable: Vec<&'static str>,
    ) -> Result<(SubmittedValues, Vec<String>), AdminReply> {
        let p = self.p;
        let invalid: Vec<&str> = unavailable
            .into_iter()
            .filter(|field| !available.contains(field) && has_param(call, field))
            .collect();
        if !invalid.is_empty() {
            let message = p
                .shell
                .helpers
                .translate("Invalid parameter(s): %s")
                .replacen("%s", &invalid.join(", "), 1);
            let why = p
                .shell
                .helpers
                .translate("This setting is not available on this site.");
            let params = Value::map(invalid.iter().map(|f| (*f, Value::from(why.as_str()))));
            return Err(error_body_reply(
                400,
                "rest_invalid_param",
                message,
                Value::map([("status", Value::Int(400)), ("params", params)]),
            ));
        }
        let (values, written) = match self.page.submitted_values(call) {
            Some(values) => {
                let written = values.iter().map(|(name, _)| name.clone()).collect();
                (values, written)
            }
            None => {
                let written = available.iter().map(|field| (*field).to_owned()).collect();
                (self.field_values(call, available), written)
            }
        };
        // Checked against their schema already: lists (`rest_sanitize_array()`).
        let (legacy, legacy_names) = if self.page.legacy_args() {
            let legacy = param(call, "legacy")
                .map(|pairs| parse_legacy_values(&rest_list(pairs).unwrap_or_default()));
            let legacy_names = param(call, "legacyNames")
                .map(|names| parse_legacy_names(&rest_list(names).unwrap_or_default()))
                .unwrap_or_default();
            (legacy, legacy_names)
        } else {
            (None, Vec::new())
        };
        let submitted = SubmittedValues {
            values,
            legacy,
            legacy_names,
            user: call.user,
        };
        Ok((submitted, written))
    }

    /// The fields given (of `available`, then the page's extra values) and not null, sanitized as
    /// `rest_sanitize_value_from_schema()` does (they were checked against their schema already).
    fn field_values(&self, call: &AdminCall, available: &[&'static str]) -> Vec<(String, Value)> {
        let properties = self.page.value_properties();
        available
            .iter()
            .chain(self.page.extra_values())
            .filter_map(|field| match param(call, field) {
                None | Some(Value::Null) => None,
                Some(value) => {
                    let value = match properties.iter().find(|(name, _)| name == field) {
                        Some((_, schema)) => sanitize_value(value, schema),
                        None => value.clone(),
                    };
                    Some(((*field).to_owned(), value))
                }
            })
            .collect()
    }

    /// The bridge's `$_POST`: the fields as the classic form posts them (a boolean is a checkbox: its on-value, or
    /// its off-value, or nothing; any other value as a string, or an array of strings), then every `legacy` control
    /// but one named like a field (the save ignores it too).
    fn post_values(&self, submitted: &SubmittedValues) -> Vec<(String, HookValue)> {
        let checkboxes = self.page.checkbox_values();
        let mut post = Vec::new();
        for (field, value) in &submitted.values {
            let posted = match value {
                Value::Bool(checked) => {
                    let (on, off) = checkboxes
                        .iter()
                        .find(|(name, _, _)| name == field)
                        .map_or(("1", None), |(_, on, off)| (*on, *off));
                    let posted = if *checked { Some(on) } else { off };
                    posted.map(|v| HookValue::Str(v.to_owned()))
                }
                value => Some(form_value(&hook_value(value))),
            };
            if let Some(posted) = posted {
                post.push((field.clone(), posted));
            }
        }
        let fields = self.fields.borrow();
        for (name, value) in submitted.legacy.iter().flatten() {
            if !fields.contains(&name.as_str()) {
                post.push((name.clone(), form_value(&hook_value(value))));
            }
        }
        post
    }
}

/// `value` as a form posts it: a string (PHP's `(string)` cast of a scalar: `true` is `1`; `false` and `null` are
/// empty), or an array of such values.
fn form_value(value: &HookValue) -> HookValue {
    match value {
        HookValue::Array(items) => HookValue::Array(
            items
                .iter()
                .map(|(key, item)| (key.clone(), form_value(item)))
                .collect(),
        ),
        HookValue::Str(_) | HookValue::Bytes(_) => value.clone(),
        other => match php_string(other) {
            Some(bytes) => match String::from_utf8(bytes) {
                Ok(text) => HookValue::Str(text),
                Err(err) => HookValue::Bytes(err.into_bytes()),
            },
            None => other.clone(),
        },
    }
}

/// `prepare_settings_errors()`: each error's notice (with its markup) and the field of the screen it is about
/// (`field_for`, the page's `get_field_for_error()`).
pub(crate) fn prepare_errors(
    p: &SettingsPorts,
    errors: &[SettingsError],
    field_for: impl Fn(&SettingsError) -> Result<Option<String>, AdminError>,
) -> Result<Vec<PreparedError>, AdminError> {
    errors
        .iter()
        .map(|e| {
            Ok(PreparedError {
                setting: e.setting.clone(),
                code: e.code.clone(),
                notice: notice(p, &e.message, &e.kind, true),
                field: field_for(e)?,
            })
        })
        .collect()
}

impl WriteStage for SettingsStage<'_> {
    /// `update_item_permissions_check()`: the capability `option_page_capability_{page}` gives, then the page's own
    /// checks ([`SettingsPage::authorize_save`]); then the `settings` area (a save cannot run without it: 501, nothing
    /// written); then the request's fields.
    fn authorize(&self, call: &AdminCall) -> Result<(), AdminError> {
        let p = self.p;
        let capability = p
            .shell
            .hooks
            .apply_filters(
                &format!("option_page_capability_{}", self.page.page()),
                &[Value::from("manage_options")],
            )
            .map_err(|failure| failed(&p.shell, failure))?;
        let capability = match capability {
            Value::String(capability) => capability,
            _ => String::new(),
        };
        if !p.shell.identity.can(call.user, &capability, &[]) {
            return Err(forbidden(p, call));
        }
        self.page.authorize_save(p, call)?;
        if p.allowed.is_none() || p.errors.is_none() {
            return Err(AdminError::Unavailable {
                area: "settings".into(),
            });
        }
        *self.save_state.borrow_mut() = self.page.begin_save(p)?;
        let available = self.page.fields(p)?;
        let unavailable = self.page.unavailable_fields(p)?;
        match self.submitted(call, &available, unavailable) {
            Ok((submitted, written)) => {
                *self.submitted.borrow_mut() = Some(submitted);
                *self.fields.borrow_mut() = available;
                // A callback on the route's own hooks (`admin_init` among them) means the classic path: the save reads
                // the group after `admin_init`, as the reference does. Else the group is read now, once, to learn its
                // options' write hooks, and kept for the save (no `admin_init` callback can run in between).
                let page = self.page.page();
                let classic = route_hooks(page)
                    .iter()
                    .any(|hook| p.shell.helpers.has_action(hook));
                if !classic && let Some(kept) = &self.kept {
                    let groups = checked(p, kept.read_and_keep())?;
                    let written: Vec<&str> = written.iter().map(String::as_str).collect();
                    *self.hooks.borrow_mut() = option_write_hooks(page, &written, &groups);
                }
                Ok(())
            }
            Err(refusal) => {
                let error = AdminError::Handler {
                    code: "rest_invalid_param".into(),
                    message: String::new(),
                    status: refusal.status,
                };
                *self.refusal.borrow_mut() = Some(refusal);
                Err(error)
            }
        }
    }

    fn authorized_hooks(&self) -> Vec<String> {
        self.hooks.borrow().clone()
    }

    /// The menu, which fires the guarded `admin_init` once per request (a redirect or an exit there answers 409
    /// `admin_init_redirect`, from the PHP edge). A settings save enters no screen.
    fn enter_classic(&self, call: &AdminCall) -> Result<Option<Box<dyn ScreenScope>>, AdminError> {
        self.p.shell.menu.entries(call.user)?;
        Ok(None)
    }

    /// The legacy bridge: `$_POST` holds the fields and every `legacy` control, plus `option_page`.
    fn fill_legacy(&self, _call: &AdminCall) -> Result<Option<Box<dyn Restore>>, AdminError> {
        let post = self
            .submitted
            .borrow()
            .as_ref()
            .map(|submitted| self.post_values(submitted))
            .unwrap_or_default();
        Ok(Some(self.p.helpers.fill_post(&post, self.page.page())))
    }

    /// The save, then the reference's answer: 400 `admin_settings_errors` for an `error` item (with the fresh settings
    /// when the user may read them), else the fresh settings (or nothing, for a user who may not read them) plus the
    /// save's notices. A page that answers its save itself ([`SettingsPage::update`]) answers instead.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = self.p;
        let submitted = self.submitted.take().unwrap_or(SubmittedValues {
            values: Vec::new(),
            legacy: None,
            legacy_names: Vec::new(),
            user: call.user,
        });
        if let Some(answer) = self.page.update(p, call, &submitted) {
            return answer;
        }
        let errors = self.page.save(p, submitted)?;
        let items = prepare_errors(p, &errors, |e| self.page.field_for_error(p, e))?;
        let capability = self.page.read_capability(p, call.user)?;
        let mut fresh = if p.shell.identity.can(call.user, &capability, &[]) {
            self.page.settings(p, call.user)?
        } else {
            IndexMap::new()
        };
        // A partial write (spec): the areas the save skipped, listed as a read lists them, whether or not the save
        // raised errors (WordPress saves either way).
        let skipped = p.skipped.borrow().clone();
        if let Some(first) = items.iter().find(|item| item.notice.kind == "error") {
            let mut data = vec![
                ("status", Value::Int(400)),
                (
                    "errors",
                    Value::List(items.iter().map(PreparedError::to_value).collect()),
                ),
            ];
            if !fresh.is_empty() {
                list_unavailable(&mut fresh, &skipped);
                data.push(("settings", Value::Map(fresh)));
            } else if !skipped.is_empty() {
                // No settings for a user who may not read them: the areas go beside the errors.
                let areas = skipped.iter().map(|area| Value::from(*area)).collect();
                data.push(("unavailable", Value::List(areas)));
            }
            return Ok(error_body_reply(
                400,
                "admin_settings_errors",
                first.notice.message.clone(),
                Value::map(data),
            ));
        }
        list_unavailable(&mut fresh, &skipped);
        // `prepare_save_notices()`: each item's type, message and markup.
        let notices = items.iter().map(|item| item.notice.to_value()).collect();
        fresh.insert("notices".into(), Value::List(notices));
        Ok(AdminReply::ok(Value::Map(fresh)))
    }

    fn screen_hooks(&self, _call: &AdminCall, _reply: &mut AdminReply) -> Result<(), AdminError> {
        Ok(())
    }
}

/// Adds `skipped` to the body's `unavailable` (kept in place when the body lists some already, else added last).
fn list_unavailable(body: &mut IndexMap<String, Value>, skipped: &[&'static str]) {
    if skipped.is_empty() {
        return;
    }
    let unavailable = body
        .entry("unavailable".to_owned())
        .or_insert_with(|| Value::List(Vec::new()));
    if let Value::List(areas) = unavailable {
        for area in skipped {
            if !areas.contains(&Value::from(*area)) {
                areas.push(Value::from(*area));
            }
        }
    }
}

/// One settings error as the answer gives it.
pub(crate) struct PreparedError {
    setting: String,
    code: String,
    pub(crate) notice: SettingsNotice,
    field: Option<String>,
}

impl PreparedError {
    /// `{setting, code, message, type, field, markup?}`.
    pub(crate) fn to_value(&self) -> Value {
        let mut entries = vec![
            ("setting", Value::from(self.setting.as_str())),
            ("code", Value::from(self.code.as_str())),
            ("message", Value::from(self.notice.message.as_str())),
            ("type", Value::from(self.notice.kind.as_str())),
            (
                "field",
                self.field.as_deref().map_or(Value::Null, Value::from),
            ),
        ];
        if let Some(markup) = &self.notice.markup {
            entries.push(("markup", Value::from(markup.as_str())));
        }
        Value::map(entries)
    }
}

/// `$request->get_param( $name )`: the body, then the query.
pub(crate) fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    call.body.get(name).or_else(|| call.query.get(name))
}

/// `$request->has_param( $name )`.
fn has_param(call: &AdminCall, name: &str) -> bool {
    param(call, name).is_some()
}
