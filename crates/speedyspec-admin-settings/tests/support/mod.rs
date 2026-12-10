//! A world of fakes for the settings controller: a fake `SettingsPage`, the capabilities and filters it is checked
//! with, the options, the menu (`admin_init`), the legacy bridge (`fill_post`) and the settings ports, each logging
//! what it is asked in one shared log.
#![allow(dead_code)]

pub mod all;
pub mod classic;
pub mod discussion;
pub mod general;
pub mod privacy;
pub mod reading;
pub mod writing;

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers, Restore};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPath, CapturedAsset, ClassicAdmin,
    ClassicEnvironment, FormPost, MenuEntry, MenuSource, RouteName, ScreenEntry, ScreenScope,
};
use speedyspec_admin_settings::{
    ActionPrinter, SettingsHelpers, SettingsPage, SettingsPorts, SettingsPortsFactory,
    SubmittedValues, TagAttributes, TimezoneChoice, TimezoneTransition,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, ResponseCookies, RestoreGlobals, ScreenExitAnswer,
    SettingsError, ShellFailure, ShellHelpers, ShellHooks, ShellPorts,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::{RawTranslations, ReadError, TranslationFileReader};
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_scripts_contracts::DependencyKind;
use speedyspec_wp_settings_contracts::{
    AllowedGroups, AllowedOptions, SettingsApiError, SettingsErrors,
};
use speedyspec_wp_users_contracts::UserId;

pub type Log = Rc<RefCell<Vec<String>>>;

pub const ADMIN: &str = "https://site.test/wp-admin/";

/// One `fill_post()` call: the values and the option page.
pub type Filled = (Vec<(String, HookValue)>, String);

/// One `kses()` call's allowed elements, each with its attributes.
pub type KsesAllowed = Vec<(String, Vec<String>)>;

/// The action callbacks `print_on_action` added, by hook (shared with the classic screen, which runs them).
pub type Printers = Rc<RefCell<HashMap<String, ActionPrinter>>>;

// ---- The page ---------------------------------------------------------------------------------------------------

/// A settings page whose fields, body and save answer are set by the test; `save` logs what it was given.
pub struct FakePage {
    pub page: &'static str,
    pub fields: Vec<&'static str>,
    pub unavailable: Vec<&'static str>,
    pub body: IndexMap<String, Value>,
    pub errors: Vec<SettingsError>,
    pub checkboxes: &'static [(&'static str, &'static str, Option<&'static str>)],
    pub saved: RefCell<Vec<SubmittedValues>>,
    pub log: Log,
}

impl SettingsPage for FakePage {
    fn page(&self) -> &'static str {
        self.page
    }
    fn fields(&self, _: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(self.fields.clone())
    }
    fn unavailable_fields(&self, _: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
        Ok(self.unavailable.clone())
    }
    fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
        self.checkboxes
    }
    fn settings(
        &self,
        _: &SettingsPorts,
        _: Option<u64>,
    ) -> Result<IndexMap<String, Value>, AdminError> {
        self.log.borrow_mut().push("settings".into());
        Ok(self.body.clone())
    }
    fn save(
        &self,
        _: &SettingsPorts,
        values: SubmittedValues,
    ) -> Result<Vec<SettingsError>, AdminError> {
        self.log.borrow_mut().push("save".into());
        self.saved.borrow_mut().push(values);
        Ok(self.errors.clone())
    }
}

// ---- The world --------------------------------------------------------------------------------------------------

/// Who may do what, the filters' answers, the options and what has callbacks; every port logs into `log`.
pub struct World {
    pub log: Log,
    /// The capabilities of user 1 (user 2 has none).
    pub caps: RefCell<Vec<String>>,
    /// Filter name => the value it answers (unfiltered when absent).
    pub filters: RefCell<HashMap<String, Value>>,
    /// The hooks with a callback (`has_action`).
    pub hooked: RefCell<HashSet<String>>,
    pub options: RefCell<HashMap<String, HookValue>>,
    /// Each `update_option()`, in order: the name and the value.
    pub written: RefCell<Vec<(String, HookValue)>>,
    /// `$wp_settings_errors`.
    pub settings_errors: RefCell<Vec<SettingsError>>,
    /// `timezone_identifiers_list( DateTimeZone::ALL_WITH_BC )`.
    pub zones: Vec<String>,
    /// The plugin failure the helpers captured (`take_failure`).
    pub failure: RefCell<Option<ShellFailure>>,
    /// The allowed options and settings errors are bound (the `settings` area).
    pub settings_bound: bool,
    pub allowed: RefCell<AllowedGroups>,
    /// `allowed_options()` fails (a plugin's `allowed_options` filter died).
    pub allowed_fails: std::cell::Cell<bool>,
    /// What `fill_post` was given: the values and the option page.
    pub filled: RefCell<Vec<Filled>>,
    /// What `kses` was asked to allow.
    pub kses_allowed: RefCell<Vec<KsesAllowed>>,
    /// The constants defined, with their values.
    pub constants: RefCell<HashMap<String, HookValue>>,
    /// `get_locale()`.
    pub locale: RefCell<String>,
    /// Whether each zone is in daylight saving time now (a zone absent is one PHP refuses).
    pub dst: RefCell<HashMap<String, bool>>,
    /// The next transition of each zone (none when absent).
    pub transitions: RefCell<HashMap<String, TimezoneTransition>>,
    /// The timezone a preview applies (`pre_option_timezone_string`, `pre_option_gmt_offset`) while its guard lives.
    pub previewed: Rc<RefCell<Option<(String, HookValue)>>>,
    /// The filters whose callback calls `wp_die()`.
    pub dying_filters: RefCell<HashSet<String>>,
    /// The helper in which a plugin callback calls `wp_die()` (kept for `take_failure`).
    pub dying_helper: RefCell<Option<&'static str>>,
    /// The network's options (`get_site_option`; `false` when absent).
    pub site_options: RefCell<HashMap<String, HookValue>>,
    /// What `wp_generate_password()` answers (`random_password` filtered), when set; else `pw` and a counter.
    pub password: RefCell<Option<String>>,
    /// How many passwords were generated.
    pub passwords: std::cell::Cell<u32>,
    /// How many times each option was read (`get_option`, its `option_{name}` filters included).
    pub option_reads: RefCell<HashMap<String, u32>>,
    /// The options whose `option_{name}` filter calls `wp_die()` (kept for `take_failure`).
    pub dying_options: RefCell<HashSet<String>>,
    /// The options whose `update_option` hooks call `wp_die()` (kept for `take_failure`; nothing is written).
    pub dying_updates: RefCell<HashSet<String>>,
    /// `is_utf8_charset()`.
    pub utf8: std::cell::Cell<bool>,
    /// The action callbacks `print_on_action` added and not removed yet.
    pub printers: Printers,
    /// The posts `get_post()` finds, by id: each one's `post_status` column.
    pub posts: RefCell<HashMap<u64, String>>,
    /// The features `current_theme_supports()` answers true for.
    pub theme_supports: RefCell<HashSet<String>>,
    /// Loading the menu fails as an `admin_init` callback's `wp_die()` does.
    pub menu_dies: std::cell::Cell<bool>,
}

impl World {
    pub fn new() -> Rc<World> {
        Rc::new(World {
            log: Rc::default(),
            caps: RefCell::new(vec!["manage_options".into()]),
            filters: RefCell::default(),
            hooked: RefCell::new(HashSet::from(["admin_init".to_owned()])),
            options: RefCell::default(),
            written: RefCell::default(),
            settings_errors: RefCell::default(),
            failure: RefCell::default(),
            zones: vec![
                "America/New_York".into(),
                "Europe/Paris".into(),
                "UTC".into(),
            ],
            settings_bound: true,
            allowed: RefCell::new(vec![(
                "general".into(),
                vec!["blogname".into(), "acme_extra".into()],
            )]),
            allowed_fails: std::cell::Cell::new(false),
            filled: RefCell::default(),
            kses_allowed: RefCell::default(),
            constants: RefCell::default(),
            locale: RefCell::new("en_US".into()),
            dst: RefCell::new(HashMap::from([
                ("America/New_York".to_owned(), false),
                ("Europe/Paris".to_owned(), false),
                ("UTC".to_owned(), false),
            ])),
            transitions: RefCell::default(),
            previewed: Rc::default(),
            dying_filters: RefCell::default(),
            dying_helper: RefCell::default(),
            site_options: RefCell::default(),
            password: RefCell::default(),
            passwords: std::cell::Cell::new(0),
            option_reads: RefCell::default(),
            dying_options: RefCell::default(),
            dying_updates: RefCell::default(),
            utf8: std::cell::Cell::new(true),
            printers: Rc::default(),
            posts: RefCell::default(),
            theme_supports: RefCell::default(),
            menu_dies: std::cell::Cell::new(false),
        })
    }

    /// The timezone in effect: the previewed one, else the options (as `UTC+n` without a timezone string).
    pub fn zone(&self) -> String {
        let option = |name: &str| {
            Options::get_option(self, name, None).map_or(String::new(), |v| match v {
                HookValue::Str(s) => s,
                HookValue::Int(i) => i.to_string(),
                HookValue::Float(f) => f.to_string(),
                _ => String::new(),
            })
        };
        let zone = option("timezone_string");
        if zone.is_empty() {
            format!("UTC+{}", option("gmt_offset"))
        } else {
            zone
        }
    }

    pub fn unbound() -> Rc<World> {
        let mut world = Rc::into_inner(World::new()).expect("unshared");
        world.settings_bound = false;
        Rc::new(world)
    }

    pub fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }

    pub fn note(&self, what: &str) {
        self.log.borrow_mut().push(what.to_owned());
    }

    pub fn page(&self, fields: &[&'static str]) -> FakePage {
        FakePage {
            page: "general",
            fields: fields.to_vec(),
            unavailable: Vec::new(),
            body: IndexMap::from([
                ("blogname".to_owned(), Value::from("My Site")),
                ("multisite".to_owned(), Value::Bool(false)),
            ]),
            errors: Vec::new(),
            checkboxes: &[],
            saved: RefCell::default(),
            log: self.log.clone(),
        }
    }

    pub fn ports(self: &Rc<Self>) -> SettingsPorts {
        let shell = ShellPorts {
            identity: self.clone(),
            pages: Rc::new(MemoryPageRegistry::new()),
            routes: Rc::new(MemoryRouteRegistry::new()),
            menu: self.clone(),
            options: self.clone(),
            meta: Rc::new(Unused),
            users: None,
            profiles: None,
            capabilities: None,
            user_sites: None,
            auth: None,
            tokens: None,
            changes: None,
            nonces: None,
            sites: None,
            settings_allowed: None,
            settings_errors: None,
            text_domains: None,
            translation_files: Rc::new(Unused),
            screens: None,
            scripts: None,
            styles: None,
            modules: None,
            classic: Rc::new(Unused),
            classic_admin: Rc::new(Unused),
            cookies: Rc::new(Unused),
            helpers: self.clone(),
            hooks: self.clone(),
            multisite: false,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
            members: None,
            token_scopes: None,
            read_only: Rc::new(|| false),
        };
        SettingsPorts {
            shell,
            helpers: self.clone(),
            allowed: self
                .settings_bound
                .then(|| self.clone() as Rc<dyn AllowedOptions>),
            errors: self
                .settings_bound
                .then(|| self.clone() as Rc<dyn SettingsErrors>),
            sections: None,
            rows: None,
            terms: None,
            pages: None,
            formats: None,
            site_icons: None,
            avatars: None,
            user_writes: None,
            locales: None,
            translations: None,
            post_writes: None,
            privacy: None,
            skipped: Rc::default(),
        }
    }

    pub fn factory(self: &Rc<Self>) -> SettingsPortsFactory {
        let world = self.clone();
        Rc::new(move || world.ports())
    }
}

/// A call to the settings route as user `user`, with `body`.
pub fn call(method: RestMethod, user: Option<u64>, body: Value) -> AdminCall {
    AdminCall {
        route: RouteName::new("ss-admin-api/settings-general-update").unwrap(),
        method,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body,
        user,
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

pub fn s(text: &str) -> Value {
    Value::from(text)
}

pub fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

pub fn settings_error(setting: &str, code: &str, message: &str, kind: &str) -> SettingsError {
    SettingsError {
        setting: setting.into(),
        code: code.into(),
        message: message.into(),
        kind: kind.into(),
    }
}

// ---- The ports the world answers --------------------------------------------------------------------------------

impl World {
    /// A plugin callback of `helper` calls `wp_die()`, when the test says so: kept for `take_failure`.
    fn dies_in(&self, helper: &str) {
        if *self.dying_helper.borrow() == Some(helper) {
            *self.failure.borrow_mut() = Some(ShellFailure::Died {
                message: format!("{helper} died"),
                status: 500,
            });
        }
    }
}

impl Identity for World {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        user == Some(1) && self.caps.borrow().iter().any(|c| c == capability)
    }
}

impl ShellHooks for World {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.note(&format!("filter {hook}"));
        if self.dying_filters.borrow().contains(hook) {
            return Err(ShellFailure::Died {
                message: format!("{hook} died"),
                status: 500,
            });
        }
        Ok(self
            .filters
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_else(|| args.first().cloned().unwrap_or_default()))
    }
    fn do_action(&self, hook: &str, _: &[Value]) -> Result<(), ShellFailure> {
        self.note(&format!("action {hook}"));
        Ok(())
    }
    fn apply_filters_with_user(
        &self,
        _: &str,
        _: &[Value],
        _: UserId,
    ) -> Result<Value, ShellFailure> {
        unimplemented!()
    }
}

impl MenuSource for World {
    fn entries(&self, user: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        self.note(&format!("menu {user:?}"));
        if self.menu_dies.get() {
            return Err(AdminError::Handler {
                code: "wp_die".into(),
                message: "admin_init died".into(),
                status: 500,
            });
        }
        Ok(Vec::new())
    }
}

impl Options for World {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        *self
            .option_reads
            .borrow_mut()
            .entry(name.to_owned())
            .or_default() += 1;
        if self.dying_options.borrow().contains(name) {
            *self.failure.borrow_mut() = Some(ShellFailure::Died {
                message: format!("option_{name} died"),
                status: 500,
            });
            return Ok(HookValue::Bool(false));
        }
        if let Some((zone, offset)) = &*self.previewed.borrow() {
            match name {
                "timezone_string" => return Ok(HookValue::Str(zone.clone())),
                // `wp_timezone_override_offset()` for a zone: its offset now.
                "gmt_offset" if !zone.is_empty() => {
                    let hours = if zone == "Asia/Tokyo" { 9 } else { 0 };
                    return Ok(HookValue::Int(hours));
                }
                "gmt_offset" => return Ok(offset.clone()),
                _ => {}
            }
        }
        Ok(self
            .options
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or(default.unwrap_or(HookValue::Bool(false))))
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    /// `new_admin_email` as WordPress saves it: an address that is not one is refused with its settings error and
    /// not written; a valid one is stored beside an `adminhash` (the confirmation), `admin_email` unchanged.
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.note(&format!("update_option {name}"));
        if self.dying_updates.borrow().contains(name) {
            *self.failure.borrow_mut() = Some(ShellFailure::Died {
                message: format!("update_option_{name} died"),
                status: 500,
            });
            return Ok(false);
        }
        if name == "new_admin_email" {
            let HookValue::Str(address) = &value else {
                return Ok(false);
            };
            if !address.contains('@') {
                self.settings_errors.borrow_mut().push(settings_error(
                    "new_admin_email",
                    "invalid_new_admin_email",
                    "The email address entered did not appear to be a valid email address. Please enter a valid email address.",
                    "error",
                ));
                return Ok(false);
            }
            self.options.borrow_mut().insert(
                "adminhash".into(),
                HookValue::Array(vec![(
                    speedyspec_wp_hooks_contracts::Key::Str("newemail".into()),
                    value.clone(),
                )]),
            );
        }
        self.written
            .borrow_mut()
            .push((name.to_owned(), value.clone()));
        self.options.borrow_mut().insert(name.to_owned(), value);
        Ok(true)
    }
    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        self.note(&format!("delete_option {name}"));
        Ok(self.options.borrow_mut().remove(name).is_some())
    }
}

impl AllowedOptions for World {
    fn allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.note("allowed_options");
        if self.allowed_fails.get() {
            return Err(SettingsApiError::Hook("allowed_options died".into()));
        }
        Ok(self.allowed.borrow().clone())
    }
    fn classic_allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.note("classic_allowed_options");
        if self.allowed_fails.get() {
            return Err(SettingsApiError::Hook("allowed_options died".into()));
        }
        Ok(self.allowed.borrow().clone())
    }
}

impl SettingsErrors for World {
    fn add(&self, error: SettingsError) {
        self.settings_errors.borrow_mut().push(error);
    }
    fn all(&self) -> Vec<SettingsError> {
        self.settings_errors.borrow().clone()
    }
}

/// Takes the previewed timezone away and logs `unpreview` when dropped: the preview's Memento.
struct Previewed(Rc<RefCell<Option<(String, HookValue)>>>, Log);

impl Drop for Previewed {
    fn drop(&mut self) {
        self.0.borrow_mut().take();
        self.1.borrow_mut().push("unpreview".into());
    }
}

impl Restore for Previewed {}

/// Logs `restore` when dropped: the bridge's Memento.
struct Bridge(Log);

impl Drop for Bridge {
    fn drop(&mut self) {
        self.0.borrow_mut().push("restore".into());
    }
}

impl Restore for Bridge {}

impl SettingsHelpers for World {
    fn get_site_option(&self, name: &str) -> HookValue {
        self.note(&format!("get_site_option {name}"));
        self.dies_in("get_site_option");
        self.site_options
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or(HookValue::Bool(false))
    }
    fn is_utf8_charset(&self) -> bool {
        self.note("is_utf8_charset");
        self.dies_in("is_utf8_charset");
        self.utf8.get()
    }
    fn get_locale(&self) -> String {
        self.locale.borrow().clone()
    }
    /// `{format}@{zone}`, or `{format}@UTC` in GMT.
    fn date_i18n(&self, format: &str, gmt: bool) -> String {
        self.dies_in("date_i18n");
        let zone = if gmt { "UTC".to_owned() } else { self.zone() };
        format!("{format}@{zone}")
    }
    /// `wp_date({format},{timestamp})@{zone}`.
    fn wp_date(&self, format: &str, timestamp: Option<i64>) -> String {
        let when = timestamp.map_or("now".to_owned(), |t| t.to_string());
        format!("wp_date({format},{when})@{}", self.zone())
    }
    /// A stand-in for the Tag Processor over simple markup: each `<{tag} …>` (any case) and its attributes, the first
    /// of each name, quoted or not, `None` for one written without a value.
    fn html_tag_attributes(&self, html: &str, tag: &str) -> Vec<TagAttributes> {
        self.note(&format!("html_tag_attributes {tag}"));
        tag_attributes(html, tag)
    }
    fn timezone_identifiers_list(&self) -> Vec<String> {
        self.note("timezone_identifiers_list");
        self.zones.clone()
    }
    /// A stand-in for `esc_attr()`: `"`, `<` and `>` as entities.
    fn esc_attr(&self, text: &str) -> String {
        self.note(&format!("esc_attr {text}"));
        text.replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    /// A stand-in for `sprintf()`: each `%s` in turn.
    fn sprintf(&self, format: &str, args: &[&str]) -> String {
        self.note(&format!("sprintf {format}"));
        let mut out = format.to_owned();
        for arg in args {
            out = out.replacen("%s", arg, 1);
        }
        out
    }
    fn error_log(&self, message: &str) {
        self.note(&format!("error_log {message}"));
    }
    fn translate_with_context(&self, text: &str, _: &str) -> String {
        text.to_owned()
    }
    fn translate_plural(&self, single: &str, plural: &str, number: i64) -> String {
        if number == 1 { single } else { plural }.to_owned()
    }
    fn weekday(&self, day: i64) -> String {
        [
            "Sunday",
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
        ][day as usize]
            .to_owned()
    }
    fn translate_user_role(&self, name: &str) -> String {
        format!("{name} (translated)")
    }
    /// The zones by continent, `UTC`, and a few manual offsets.
    fn timezone_choices(&self) -> Vec<TimezoneChoice> {
        self.note("timezone_choices");
        let options = |values: &[&str]| {
            values
                .iter()
                .map(|v| {
                    (
                        (*v).to_owned(),
                        v.rsplit('/').next().unwrap().replace('_', " "),
                    )
                })
                .collect()
        };
        vec![
            TimezoneChoice {
                group: "America".into(),
                options: options(&["America/New_York"]),
            },
            TimezoneChoice {
                group: "Asia".into(),
                options: options(&["Asia/Tokyo"]),
            },
            TimezoneChoice {
                group: "Europe".into(),
                options: options(&["Europe/Lisbon", "Europe/Paris"]),
            },
            TimezoneChoice {
                group: "UTC".into(),
                options: options(&["UTC"]),
            },
            TimezoneChoice {
                group: "Manual Offsets".into(),
                options: ["UTC-3.5", "UTC+0", "UTC+2", "UTC+14"]
                    .iter()
                    .map(|v| ((*v).to_owned(), (*v).replace(".5", ":30")))
                    .collect(),
            },
        ]
    }
    /// The zones of `timezone_identifiers_list( ALL_WITH_BC )` but `US/Eastern`, which is deprecated.
    fn canonical_timezone_identifiers(&self) -> Vec<String> {
        self.zones
            .iter()
            .filter(|zone| *zone != "US/Eastern")
            .cloned()
            .collect()
    }
    fn timezone_in_dst(&self, zone: &str) -> Option<bool> {
        self.note(&format!("timezone_in_dst {zone}"));
        self.dst.borrow().get(zone).copied()
    }
    fn next_timezone_transition(&self, zone: &str) -> Option<TimezoneTransition> {
        self.transitions.borrow().get(zone).copied()
    }
    /// The formats' tags stripped; anything else as it is.
    fn sanitize_option(&self, name: &str, value: HookValue) -> HookValue {
        self.note(&format!("sanitize_option {name}"));
        match (name, value) {
            ("date_format" | "time_format", HookValue::Str(format)) => {
                HookValue::Str(strip_tags(&format))
            }
            (_, value) => value,
        }
    }
    fn constant(&self, name: &str) -> Option<HookValue> {
        self.constants.borrow().get(name).cloned()
    }
    fn preview_timezone(&self, timezone_string: &str, gmt_offset: HookValue) -> Box<dyn Restore> {
        self.note(&format!(
            "preview_timezone {timezone_string:?} {gmt_offset:?}"
        ));
        *self.previewed.borrow_mut() = Some((timezone_string.to_owned(), gmt_offset));
        Box::new(Previewed(self.previewed.clone(), self.log.clone()))
    }
    /// `%1$s` as the first argument, `%2$s` as the second, `%2$l` as the second's items joined as `wp_sprintf_l()`
    /// joins them by default.
    fn wp_sprintf(&self, format: &str, args: &[HookValue]) -> String {
        self.note(&format!("wp_sprintf {format}"));
        self.dies_in("wp_sprintf");
        let scalar = |value: &HookValue| match value {
            HookValue::Str(s) => s.clone(),
            other => format!("{other:?}"),
        };
        let mut out = format.replacen("%1$s", &scalar(&args[0]), 1);
        if let Some(HookValue::Array(items)) = args.get(1) {
            let items: Vec<String> = items.iter().map(|(_, v)| scalar(v)).collect();
            let list = match items.as_slice() {
                [only] => only.clone(),
                [a, b] => format!("{a} and {b}"),
                [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
                [] => String::new(),
            };
            out = out.replacen("%2$l", &list, 1);
        } else if let Some(second) = args.get(1) {
            out = out.replacen("%2$s", &scalar(second), 1);
        }
        out
    }
    fn wp_generate_password(&self, length: u32, special_chars: bool) -> String {
        self.note(&format!("wp_generate_password {length} {special_chars}"));
        self.dies_in("wp_generate_password");
        self.passwords.set(self.passwords.get() + 1);
        self.password
            .borrow()
            .clone()
            .unwrap_or_else(|| format!("pw{:06}", self.passwords.get()))
    }
    /// `_wp_connectors_mask_api_key()`: bullets for all but the last four characters (at most 16), a key of four
    /// characters or fewer as it is.
    fn connectors_mask_api_key(&self, key: &str) -> String {
        self.note("connectors_mask_api_key");
        if key.len() <= 4 {
            return key.to_owned();
        }
        "\u{2022}".repeat((key.len() - 4).min(16)) + &key[key.len() - 4..]
    }
    fn fill_post(&self, values: &[(String, HookValue)], option_page: &str) -> Box<dyn Restore> {
        self.note("fill_post");
        self.filled
            .borrow_mut()
            .push((values.to_vec(), option_page.to_owned()));
        Box::new(Bridge(self.log.clone()))
    }
    fn force_show_avatars(&self) -> Box<dyn Restore> {
        self.note("force_show_avatars");
        Box::new(Logged(self.log.clone(), "unforce_show_avatars"))
    }
    fn post_row_status(&self, id: u64) -> Option<String> {
        self.note(&format!("get_post {id}"));
        self.posts.borrow().get(&id).cloned()
    }
    fn get_post_status(&self, id: u64) -> Option<String> {
        self.note(&format!("get_post_status {id}"));
        self.dies_in("get_post_status");
        self.posts.borrow().get(&id).cloned()
    }
    /// `https://site.test/?page_id={id}` for a post that exists.
    fn get_permalink(&self, id: u64) -> Option<String> {
        self.note(&format!("get_permalink {id}"));
        self.dies_in("get_permalink");
        self.posts
            .borrow()
            .contains_key(&id)
            .then(|| format!("https://site.test/?page_id={id}"))
    }
    fn current_theme_supports(&self, feature: &str) -> bool {
        self.note(&format!("current_theme_supports {feature}"));
        self.dies_in("current_theme_supports");
        self.theme_supports.borrow().contains(feature)
    }
    fn print_on_action(
        &self,
        hook: &str,
        callback: &'static str,
        print: ActionPrinter,
    ) -> Box<dyn Restore> {
        self.note(&format!("print_on_action {hook} {callback}"));
        self.printers.borrow_mut().insert(hook.to_owned(), print);
        Box::new(Unprint {
            printers: self.printers.clone(),
            hook: hook.to_owned(),
            log: self.log.clone(),
        })
    }
}

/// Logs `.1` when dropped: a helper's Memento.
struct Logged(Log, &'static str);

impl Drop for Logged {
    fn drop(&mut self) {
        self.0.borrow_mut().push(self.1.into());
    }
}

impl Restore for Logged {}

/// Removes an added action callback when dropped.
struct Unprint {
    printers: Printers,
    hook: String,
    log: Log,
}

impl Drop for Unprint {
    fn drop(&mut self) {
        self.printers.borrow_mut().remove(&self.hook);
        self.log
            .borrow_mut()
            .push(format!("remove_action {}", self.hook));
    }
}

impl Restore for Unprint {}

/// Each `<{tag} …>` start tag of `html` (any case) and its attributes: the first of each (lowercased) name, its value
/// quoted with `"` or `'`, or bare, `None` without one.
pub fn tag_attributes(html: &str, tag: &str) -> Vec<TagAttributes> {
    let lower = html.to_ascii_lowercase();
    let open = format!("<{}", tag.to_ascii_lowercase());
    let mut tags = Vec::new();
    let mut from = 0;
    while let Some(start) = lower[from..].find(&open) {
        let start = from + start + open.len();
        // A whole tag name: `<inputx` is not `<input`.
        if lower[start..]
            .chars()
            .next()
            .is_some_and(|c| !matches!(c, ' ' | '\t' | '\n' | '/' | '>'))
        {
            from = start;
            continue;
        }
        let end = lower[start..].find('>').map_or(html.len(), |e| start + e);
        let mut rest = html[start..end].trim_end_matches('/');
        let mut attributes: TagAttributes = Vec::new();
        loop {
            rest = rest.trim_start_matches([' ', '\t', '\n', '/']);
            if rest.is_empty() {
                break;
            }
            let name_end = rest.find(['=', ' ', '\t', '\n', '/']).unwrap_or(rest.len());
            let name = rest[..name_end].to_ascii_lowercase();
            rest = &rest[name_end..];
            let value = if let Some(after) = rest.strip_prefix('=') {
                let (value, remaining) = match after.chars().next() {
                    Some(quote @ ('"' | '\'')) => {
                        let close = after[1..].find(quote).map_or(after.len(), |c| c + 1);
                        (&after[1..close], &after[(close + 1).min(after.len())..])
                    }
                    _ => {
                        let stop = after.find([' ', '\t', '\n']).unwrap_or(after.len());
                        (&after[..stop], &after[stop..])
                    }
                };
                rest = remaining;
                Some(value.to_owned())
            } else {
                None
            };
            if !attributes.iter().any(|(n, _)| *n == name) {
                attributes.push((name, value));
            }
        }
        tags.push(attributes);
        from = end;
    }
    tags
}

impl RedirectHelpers for World {
    fn admin_url(&self) -> String {
        ADMIN.into()
    }
    fn validate_redirect(&self, _: &str) -> String {
        unimplemented!()
    }
}

/// `wp_strip_all_tags()`: every tag dropped.
fn strip_tags(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.trim().to_owned()
}

impl ShellHelpers for World {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, s: &str) -> String {
        strip_tags(s)
    }
    /// A stand-in for `wp_kses()`: drops the tags (and the attributes) `allowed` does not name.
    fn kses(&self, html: &str, allowed: &[(&str, &[&str])]) -> String {
        self.kses_allowed.borrow_mut().push(
            allowed
                .iter()
                .map(|(tag, attrs)| {
                    (
                        (*tag).to_owned(),
                        attrs.iter().map(|a| (*a).to_owned()).collect(),
                    )
                })
                .collect(),
        );
        let mut out = String::new();
        let mut rest = html;
        while let Some(open) = rest.find('<') {
            out.push_str(&rest[..open]);
            let close = rest[open..].find('>').map_or(rest.len(), |c| open + c);
            let tag = &rest[open + 1..close];
            let closing = tag.starts_with('/');
            let name: String = tag
                .trim_start_matches('/')
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            if let Some((_, attrs)) = allowed.iter().find(|(t, _)| *t == name) {
                if closing {
                    out.push_str(&format!("</{name}>"));
                } else {
                    let kept: Vec<&str> = tag[name.len()..]
                        .split_whitespace()
                        .filter(|a| attrs.iter().any(|n| a.starts_with(&format!("{n}="))))
                        .collect();
                    let attrs: String = kept.iter().map(|a| format!(" {a}")).collect();
                    out.push_str(&format!("<{name}{attrs}>"));
                }
            }
            rest = &rest[(close + 1).min(rest.len())..];
        }
        out.push_str(rest);
        out
    }
    /// A stand-in for `esc_url()` on a relative URL: `&` as `&#038;`.
    fn esc_url(&self, url: &str) -> String {
        self.dies_in("esc_url");
        url.replace('&', "&#038;")
    }
    /// A hook with a callback: one the test hooked, or a printer `print_on_action` added and has not removed.
    fn has_action(&self, hook: &str) -> bool {
        self.printers.borrow().contains_key(hook) || self.hooked.borrow().contains(hook)
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }

    fn home_url(&self, _: &str) -> String {
        unimplemented!()
    }
    fn is_rtl(&self) -> bool {
        unimplemented!()
    }
    fn timezone_string(&self) -> String {
        unimplemented!()
    }
    /// `url` with `key=value` added, unencoded.
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String {
        let separator = if url.contains('?') { '&' } else { '?' };
        format!("{url}{separator}{key}={value}")
    }
    fn remove_query_args(&self, _: &[&str], _: &str) -> String {
        unimplemented!()
    }
    /// A stand-in for `wp_kses_post()`: `<script>` tags dropped.
    fn kses_post(&self, html: &str) -> String {
        self.note(&format!("kses_post {html}"));
        html.replace("<script>", "").replace("</script>", "")
    }
    fn cookie_hash(&self) -> String {
        unimplemented!()
    }
    fn cookie_path(&self) -> String {
        unimplemented!()
    }
    fn is_ssl(&self) -> bool {
        unimplemented!()
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        unimplemented!()
    }
    /// A stand-in for `html_entity_decode()`: `&amp;`, `&quot;`, `&#039;`, `&#8212;`, `&mdash;`, `&lt;` and `&gt;`.
    fn html_entity_decode(&self, s: &str) -> String {
        s.replace("&quot;", "\"")
            .replace("&#8212;", "\u{2014}")
            .replace("&mdash;", "\u{2014}")
            .replace("&#039;", "'")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    }
    fn admin_url_to(&self, path: &str) -> String {
        self.note(&format!("admin_url {path}"));
        self.dies_in("admin_url");
        format!("{ADMIN}{path}")
    }
    fn user_admin_url(&self) -> String {
        unimplemented!()
    }
    fn dashboard_url(&self, _: UserId) -> String {
        unimplemented!()
    }
    fn has_active_blog(&self, _: UserId) -> bool {
        unimplemented!()
    }
    fn is_allowed_http_origin(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn is_admin_origin(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn request_cookie(&self, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn set_current_user(&self, _: UserId) {
        unimplemented!()
    }
    fn authenticated_app_password(&self) -> Option<String> {
        unimplemented!()
    }
    fn admin_email_verification(&self, _: &str) -> Value {
        unimplemented!()
    }
    fn now(&self) -> i64 {
        unimplemented!()
    }
    fn maintenance_started(&self) -> Option<i64> {
        unimplemented!()
    }
    fn site_url(&self) -> String {
        unimplemented!()
    }
    fn admin_origin(&self) -> Option<String> {
        unimplemented!()
    }
    fn uuid4(&self) -> String {
        unimplemented!()
    }
    fn page_screen(&self, _: &str, _: AdminContext) -> ScreenEntry {
        unimplemented!()
    }
    fn menu_refuses_screen(&self, _: &str, _: AdminContext) -> bool {
        unimplemented!()
    }
    fn set_data_exit_answer(&self, _: Option<DataExitAnswer>) {
        unimplemented!()
    }
    fn captured_assets(&self, _: DependencyKind, _: &[String]) -> Vec<CapturedAsset> {
        unimplemented!()
    }
    fn ajax_url(&self) -> String {
        "/wp-admin/admin-ajax.php".into()
    }
    fn number_format(&self) -> (String, String) {
        unimplemented!()
    }
    fn snapshot_globals(&self, _: &[&str]) -> RestoreGlobals {
        unimplemented!()
    }
    fn set_screen_exit_answer(&self, _: Option<ScreenExitAnswer>) {
        unimplemented!()
    }
    fn sanitize_key(&self, _: &str) -> String {
        unimplemented!()
    }
    fn user_option_name(&self, _: &str) -> String {
        unimplemented!()
    }
    fn post_types(&self) -> Vec<String> {
        unimplemented!()
    }
    fn taxonomies(&self) -> Vec<String> {
        unimplemented!()
    }
    fn lang_dir(&self) -> String {
        unimplemented!()
    }
    fn template_directory(&self) -> String {
        unimplemented!()
    }
    fn stylesheet_directory(&self) -> String {
        unimplemented!()
    }
    fn script_textdomain(&self, _: &str, _: &str, _: &str, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn rest_url(&self) -> String {
        unimplemented!()
    }
    fn defer_admin_init(&self) -> bool {
        unimplemented!()
    }
    fn options_head(&self) -> String {
        unimplemented!()
    }
    fn sanitize_text_field(&self, _: &str) -> String {
        unimplemented!()
    }
    fn set_transient(&self, _: &str, _: HookValue, _: i64) -> bool {
        unimplemented!()
    }
    fn load_default_textdomain(&self, locale: &str) -> bool {
        self.note(&format!("load_default_textdomain {locale}"));
        true
    }
    fn wp_get_referer(&self) -> Option<String> {
        unimplemented!()
    }
    fn deprecated_argument(&self, function: &str, _: &str, _: &str) {
        self.note(&format!("_deprecated_argument {function}"));
    }
    fn sanitize_url(&self, _: &str) -> String {
        unimplemented!()
    }
}

// ---- The ports no test reaches ----------------------------------------------------------------------------------

struct Unused;

impl ClassicEnvironment for Unused {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

impl ClassicAdmin for Unused {
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn user_can_access(&self, _: &AdminPath, _: Option<u64>) -> bool {
        unimplemented!()
    }
    fn page_title(&self) -> String {
        unimplemented!()
    }
    fn page_parent(&self) -> Option<String> {
        unimplemented!()
    }
    fn resolve_legacy(&self, _: &str, _: Option<u64>) -> Option<Value> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

impl ResponseCookies for Unused {
    fn set_cookie(&self, _: &str) {
        unimplemented!()
    }
}

impl DatabaseHealth for Unused {
    fn answers(&self) -> bool {
        unimplemented!()
    }
}

impl TranslationFileReader for Unused {
    fn read(&self, _: &Path) -> Result<RawTranslations, ReadError> {
        unimplemented!()
    }
}

impl Metadata for Unused {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        unimplemented!()
    }
    fn update(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        unimplemented!()
    }
    fn delete(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn exists(&self, _: &MetaType, _: ObjectId, _: &MetaKey) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get_by_mid(&self, _: &MetaType, _: MetaId) -> Result<Option<Meta>, MetadataError> {
        unimplemented!()
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
}
