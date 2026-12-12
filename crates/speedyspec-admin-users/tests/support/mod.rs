//! A world of fakes for the users routes: a fake for every port of `UsersPorts`, counting what was called, and a
//! way to call a route by name as the REST transport would. A port the tests leave unbound is `None` in the world.
//! Fakes for ports no test calls yet answer `unimplemented!()`; the tasks porting their routes fill them in.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminReply, AdminRoute, BulkActions, BulkHandlers,
    BulkOutcome, CapturedAsset, RouteHandler, RouteName, RouteRegistry, ScreenEntry, WriteScope,
    unavailable_reply,
};
use speedyspec_admin_shell::{
    DataExitAnswer, RestoreGlobals, ScreenExitAnswer, ShellFailure, ShellHelpers, ShellHooks,
};
use speedyspec_admin_users::{
    ColorSchemes, FormError, FormErrors, FormFilter, FormHooks, PeopleHelpers, ProfilePage,
    UsersPorts, users_operations, users_registrar,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_scripts_contracts::DependencyKind;
use speedyspec_wp_sites_contracts::{
    LanguagePacks, SignupCheck, Signups, SiteError, SiteMembership,
};
use speedyspec_wp_users_contracts::{
    ApplicationPassword, ApplicationPasswords, AuthorizeRequest, Capabilities, Locales, Mailer,
    NewApplicationPassword, PasswordReset, Passwords, Redacted, RoleWrites, User, UserError,
    UserField, UserId, UserQueries, UserQueryState, UserSessions, UserWriteError, UserWriteResult,
    UserWrites, Users,
};

pub const SITE: &str = "https://site.test";
pub const ADMIN: &str = "https://site.test/wp-admin/";

// ---- Capabilities -----------------------------------------------------------------------------------------------

/// One capability check: the user, the capability and its arguments.
pub type CapabilityCheck = (Option<u64>, String, Vec<Value>);

/// One bulk run: the screen, its query and the hook's arguments.
pub type BulkRun = (String, BTreeMap<String, String>, Vec<Value>);

/// `current_user_can()`: the capabilities granted to every signed-in caller, and the users `edit_user` allows.
#[derive(Default)]
pub struct FakeIdentity {
    pub granted: RefCell<BTreeSet<String>>,
    pub editable: RefCell<BTreeSet<i64>>,
    /// Capabilities refused for one user (the capability and the user), whatever is granted.
    pub denied: RefCell<BTreeSet<(String, i64)>>,
    /// Every check: the user, the capability and its arguments.
    pub asked: RefCell<Vec<CapabilityCheck>>,
}

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, args: &[Value]) -> bool {
        self.asked
            .borrow_mut()
            .push((user, capability.to_owned(), args.to_vec()));
        if user.is_none() {
            return false;
        }
        if let Some(Value::Int(target)) = args.first()
            && self
                .denied
                .borrow()
                .contains(&(capability.to_owned(), *target))
        {
            return false;
        }
        if capability == "edit_user" {
            let Some(Value::Int(target)) = args.first() else {
                panic!("edit_user is checked for a user: {args:?}")
            };
            return self.editable.borrow().contains(target);
        }
        self.granted.borrow().contains(capability)
    }
}

// ---- Metadata ---------------------------------------------------------------------------------------------------

/// User meta in memory, by user and key; `fail` makes every call fail as a database would.
#[derive(Default)]
pub struct FakeMeta {
    pub values: RefCell<HashMap<(u64, Vec<u8>), PhpValue>>,
    pub updates: RefCell<Vec<(u64, String, PhpValue)>>,
    pub deletes: RefCell<Vec<(u64, String)>>,
    pub fail: Cell<bool>,
}

impl FakeMeta {
    pub fn set(&self, user: u64, key: &str, value: &str) {
        self.values.borrow_mut().insert(
            (user, key.as_bytes().to_vec()),
            PhpValue::Str(value.as_bytes().to_vec()),
        );
    }

    pub fn value(&self, user: u64, key: &str) -> Option<PhpValue> {
        self.values
            .borrow()
            .get(&(user, key.as_bytes().to_vec()))
            .cloned()
    }

    fn check(&self, kind: &MetaType) -> Result<(), MetadataError> {
        assert_eq!(kind.name(), "user", "the users routes write user meta");
        if self.fail.get() {
            return Err(MetadataError::Db("the database went away".into()));
        }
        Ok(())
    }
}

impl Metadata for FakeMeta {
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
        kind: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        previous: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        self.check(kind)?;
        assert!(previous.is_none());
        let name = String::from_utf8_lossy(key.as_bytes()).into_owned();
        self.updates
            .borrow_mut()
            .push((object.0, name, value.clone()));
        let old = self
            .values
            .borrow_mut()
            .insert((object.0, key.as_bytes().to_vec()), value);
        Ok(match old {
            Some(_) => UpdateOutcome::Updated,
            None => UpdateOutcome::Added(MetaId(1)),
        })
    }
    fn delete(
        &self,
        kind: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: Option<PhpValue>,
        all: bool,
    ) -> Result<bool, MetadataError> {
        self.check(kind)?;
        assert!(value.is_none() && !all);
        let name = String::from_utf8_lossy(key.as_bytes()).into_owned();
        self.deletes.borrow_mut().push((object.0, name));
        Ok(self
            .values
            .borrow_mut()
            .remove(&(object.0, key.as_bytes().to_vec()))
            .is_some())
    }
    fn get(
        &self,
        kind: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        self.check(kind)?;
        assert!(single, "the users routes read single values");
        let key = key.expect("a key");
        // `get_user_meta( $id, $key, true )` of a missing key is `''`.
        Ok(self
            .values
            .borrow()
            .get(&(object.0, key.as_bytes().to_vec()))
            .cloned()
            .unwrap_or(PhpValue::Str(Vec::new())))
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

// ---- Options ----------------------------------------------------------------------------------------------------

/// Options in memory.
#[derive(Default)]
pub struct FakeOptions {
    pub values: RefCell<HashMap<String, HookValue>>,
    /// Every `add_option()`: the name and the value.
    pub added: RefCell<Vec<(String, HookValue)>>,
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        Ok(self
            .values
            .borrow()
            .get(name)
            .cloned()
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.added
            .borrow_mut()
            .push((name.to_owned(), value.clone()));
        Ok(self
            .values
            .borrow_mut()
            .insert(name.to_owned(), value)
            .is_none())
    }
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.values.borrow_mut().insert(name.to_owned(), value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

// ---- Helpers ----------------------------------------------------------------------------------------------------

/// The WordPress helpers: words untranslated, the site at [`SITE`], its admin at [`ADMIN`].
#[derive(Default)]
pub struct FakeHelpers {
    pub failure: RefCell<Option<ShellFailure>>,
    /// Every `sanitize_key()` call.
    pub sanitized: RefCell<Vec<String>>,
    /// A failure the `sanitize_key` filter meets (kept, and `''` answered, as the PHP helpers do).
    pub sanitize_key_fails: RefCell<Option<ShellFailure>>,
    /// A failure the `sanitize_text_field` filter meets (kept, and `''` answered).
    pub text_field_fails: RefCell<Option<ShellFailure>>,
    /// A failure the `home_url` filter meets (kept, and `''` answered).
    pub home_url_fails: RefCell<Option<ShellFailure>>,
    /// What the write scope's watch saw: every failure a helper met is reported to it too, as admin-php's guarded
    /// calls report to the innermost `Watch`. Taking the helpers' copy (`take_failure`) leaves this one.
    pub reported: RefCell<Option<ShellFailure>>,
}

impl FakeHelpers {
    /// A helper's filters failed: the helpers keep it, and the write running it is told.
    pub fn fail(&self, failure: ShellFailure) {
        self.reported
            .borrow_mut()
            .get_or_insert_with(|| failure.clone());
        self.failure.borrow_mut().get_or_insert(failure);
    }
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        ADMIN.into()
    }
    fn validate_redirect(&self, url: &str) -> String {
        if url.starts_with(SITE) {
            url.into()
        } else {
            String::new()
        }
    }
}

impl TextHelpers for FakeHelpers {
    fn kses_inline(&self, html: &str) -> String {
        html.into()
    }
    fn strip_all_tags(&self, s: &str) -> String {
        let mut text = String::new();
        let mut in_tag = false;
        for c in s.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        text.trim().to_owned()
    }
    fn entity_decode(&self, s: &str) -> String {
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#039;", "'")
            .replace("&amp;", "&")
    }
    fn admin_url(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
    }
    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        if url.starts_with(SITE) {
            url.into()
        } else {
            fallback.into()
        }
    }
}

impl ShellHelpers for FakeHelpers {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, s: &str) -> String {
        TextHelpers::strip_all_tags(self, s)
    }
    fn home_url(&self, path: &str) -> String {
        if let Some(failure) = self.home_url_fails.borrow_mut().take() {
            self.fail(failure);
            return String::new();
        }
        format!("{SITE}/{path}")
    }
    fn is_rtl(&self) -> bool {
        false
    }
    fn timezone_string(&self) -> String {
        unimplemented!()
    }
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String {
        let glue = if url.contains('?') { '&' } else { '?' };
        format!("{url}{glue}{key}={value}")
    }
    fn remove_query_args(&self, keys: &[&str], url: &str) -> String {
        let Some((base, query)) = url.split_once('?') else {
            return url.to_owned();
        };
        let kept: Vec<&str> = query
            .split('&')
            .filter(|pair| !keys.contains(&pair.split('=').next().unwrap_or_default()))
            .collect();
        if kept.is_empty() {
            base.to_owned()
        } else {
            format!("{base}?{}", kept.join("&"))
        }
    }
    fn kses_post(&self, _: &str) -> String {
        unimplemented!()
    }
    fn kses(&self, _: &str, _: &[(&str, &[&str])]) -> String {
        unimplemented!()
    }
    fn cookie_hash(&self) -> String {
        unimplemented!()
    }
    fn cookie_path(&self) -> String {
        unimplemented!()
    }
    fn is_ssl(&self) -> bool {
        true
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        unimplemented!()
    }
    fn html_entity_decode(&self, s: &str) -> String {
        TextHelpers::entity_decode(self, s)
    }
    fn admin_url_to(&self, path: &str) -> String {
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
        1_700_000_000
    }
    fn maintenance_started(&self) -> Option<i64> {
        unimplemented!()
    }
    fn site_url(&self) -> String {
        SITE.into()
    }
    fn admin_origin(&self) -> Option<String> {
        None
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
        unimplemented!()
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
    fn sanitize_key(&self, key: &str) -> String {
        self.sanitized.borrow_mut().push(key.to_owned());
        if let Some(failure) = self.sanitize_key_fails.borrow_mut().take() {
            self.fail(failure);
            return String::new();
        }
        key.bytes()
            .map(|b| b.to_ascii_lowercase())
            .filter(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
            .map(char::from)
            .collect()
    }
    fn user_option_name(&self, option: &str) -> String {
        format!("wp_{option}")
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
        format!("{SITE}/wp-json/")
    }
    fn defer_admin_init(&self) -> bool {
        unimplemented!()
    }
    fn options_head(&self) -> String {
        unimplemented!()
    }
    fn sanitize_text_field(&self, text: &str) -> String {
        if let Some(failure) = self.text_field_fails.borrow_mut().take() {
            self.fail(failure);
            return String::new();
        }
        text.trim().to_owned()
    }
    fn set_transient(&self, _: &str, _: HookValue, _: i64) -> bool {
        unimplemented!()
    }
    fn load_default_textdomain(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn wp_get_referer(&self) -> Option<String> {
        unimplemented!()
    }
    fn deprecated_argument(&self, _: &str, _: &str, _: &str) {
        unimplemented!()
    }
    fn has_action(&self, _: &str) -> bool {
        unimplemented!()
    }
    fn sanitize_url(&self, url: &str) -> String {
        url.into()
    }
    fn esc_url(&self, url: &str) -> String {
        url.into()
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

/// The users routes' own helpers; `languages` are the installed locales.
#[derive(Default)]
pub struct FakePeople {
    pub languages: RefCell<Vec<String>>,
}

impl PeopleHelpers for FakePeople {
    fn get_edit_user_link(&self, user: UserId) -> String {
        format!("{ADMIN}user-edit.php?user_id={}", user.0)
    }
    fn self_admin_url(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
    }
    fn sanitize_user(&self, login: &str, _: bool) -> String {
        login.trim().to_owned()
    }
    fn sanitize_url(&self, url: &str) -> String {
        url.into()
    }
    fn is_email(&self, s: &str) -> bool {
        s.contains('@')
    }
    fn site_url(&self) -> String {
        SITE.into()
    }
    fn wp_specialchars_decode(&self, s: &str) -> String {
        // ENT_NOQUOTES: quotes stay encoded.
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&amp;", "&")
    }
    fn wp_specialchars_decode_quotes(&self, s: &str) -> String {
        self.wp_specialchars_decode(&s.replace("&#039;", "'").replace("&quot;", "\""))
    }
    fn date_i18n(&self, format: &str, timestamp: i64) -> String {
        format!("{format}@{timestamp}")
    }
    fn allowed_protocols(&self) -> Vec<String> {
        ["http", "https"].map(String::from).to_vec()
    }
    fn translate_user_role(&self, name: &str) -> String {
        name.into()
    }
    fn wp_rand(&self) -> i64 {
        4
    }
    fn now(&self) -> i64 {
        1_700_000_000
    }
    fn available_languages(&self) -> Vec<String> {
        self.languages.borrow().clone()
    }
}

// ---- Hooks ------------------------------------------------------------------------------------------------------

/// WordPress's hooks: every filter fired, `enable_edit_any_user_configuration` answering `edit_any`.
pub struct FakeHooks {
    pub fired: RefCell<Vec<(String, Vec<Value>)>>,
    pub edit_any: Cell<bool>,
    pub fail: RefCell<Option<ShellFailure>>,
    /// What a filter answers instead of its first argument.
    pub answers: RefCell<HashMap<String, Value>>,
}

impl Default for FakeHooks {
    fn default() -> Self {
        FakeHooks {
            fired: RefCell::new(Vec::new()),
            edit_any: Cell::new(true),
            fail: RefCell::new(None),
            answers: RefCell::new(HashMap::new()),
        }
    }
}

impl FakeHooks {
    pub fn count(&self, hook: &str) -> usize {
        self.fired
            .borrow()
            .iter()
            .filter(|(h, _)| h == hook)
            .count()
    }
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        if let Some(failure) = self.fail.borrow_mut().take() {
            return Err(failure);
        }
        if let Some(answer) = self.answers.borrow().get(hook) {
            return Ok(answer.clone());
        }
        match hook {
            "enable_edit_any_user_configuration" => Ok(Value::Bool(self.edit_any.get())),
            _ => Ok(args.first().cloned().unwrap_or(Value::Null)),
        }
    }
    fn do_action(&self, hook: &str, args: &[Value]) -> Result<(), ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        Ok(())
    }
    fn apply_filters_with_user(
        &self,
        hook: &str,
        args: &[Value],
        _: UserId,
    ) -> Result<Value, ShellFailure> {
        self.apply_filters(hook, args)
    }
}

/// The user forms' by-reference hooks and filter swaps: `check_passwords` callbacks replace the passwords with
/// `passwords`; `user_profile_update_errors` callbacks add `add_error`; `filters` are the swapped filters in place,
/// `log` every call in order; `hooked` the (hook, callback) pairs `has_filter` finds.
#[derive(Default)]
pub struct FakeFormHooks {
    pub passwords: RefCell<Option<(String, String)>>,
    pub checked: RefCell<Vec<String>>,
    pub add_error: RefCell<Option<FormError>>,
    pub update_errors: RefCell<Vec<(Vec<FormError>, bool)>>,
    pub filters: RefCell<Vec<(String, FormFilter)>>,
    pub added: RefCell<Vec<(String, FormFilter)>>,
    pub log: RefCell<Vec<String>>,
    pub hooked: RefCell<BTreeSet<(String, String)>>,
}

impl FormHooks for FakeFormHooks {
    fn check_passwords(
        &self,
        login: &str,
        pass1: &Redacted,
        pass2: &Redacted,
    ) -> Result<(Redacted, Redacted), ShellFailure> {
        self.checked.borrow_mut().push(login.to_owned());
        self.log.borrow_mut().push("check_passwords".into());
        Ok(match &*self.passwords.borrow() {
            Some((one, two)) => (Redacted::new(one.as_str()), Redacted::new(two.as_str())),
            None => (pass1.clone(), pass2.clone()),
        })
    }
    fn profile_update_errors(
        &self,
        errors: &FormErrors,
        update: bool,
        user: &PhpValue,
    ) -> Result<(FormErrors, PhpValue), ShellFailure> {
        self.log
            .borrow_mut()
            .push("user_profile_update_errors".into());
        self.update_errors
            .borrow_mut()
            .push((errors.0.clone(), update));
        let mut errors = errors.clone();
        if let Some(extra) = self.add_error.borrow().clone() {
            errors.0.push(extra);
        }
        Ok((FormErrors(errors.grouped()), user.clone()))
    }
    fn has_filter(&self, hook: &str, callback: &str) -> bool {
        self.hooked
            .borrow()
            .contains(&(hook.to_owned(), callback.to_owned()))
    }
    fn add_filter(&self, hook: &str, filter: &FormFilter) {
        self.log.borrow_mut().push(format!("add {hook}"));
        self.added
            .borrow_mut()
            .push((hook.to_owned(), filter.clone()));
        self.filters
            .borrow_mut()
            .push((hook.to_owned(), filter.clone()));
    }
    fn remove_filter(&self, hook: &str, filter: &FormFilter) {
        self.log.borrow_mut().push(format!("remove {hook}"));
        let mut filters = self.filters.borrow_mut();
        if let Some(at) = filters.iter().position(|(h, f)| h == hook && f == filter) {
            filters.remove(at);
        }
    }
}

// ---- The write-side ports ---------------------------------------------------------------------------------------

/// `_wp_admin_rest_write()`: runs the write, counting it and its prefix. Like the PHP scope's watch, it answers a
/// helper failure met during the write (still pending in `watch`'s helpers) as `{prefix}_write_died` or
/// `{prefix}_write_failed`.
#[derive(Default)]
pub struct FakeWriteScope {
    pub runs: RefCell<Vec<String>>,
    pub watch: RefCell<Option<Rc<FakeHelpers>>>,
}

impl WriteScope for FakeWriteScope {
    fn run(
        &self,
        prefix: &str,
        write: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        self.runs.borrow_mut().push(prefix.to_owned());
        let watch = self.watch.borrow().clone();
        // A watch of this write's own: what was reported before it began is not its.
        if let Some(helpers) = &watch {
            helpers.reported.borrow_mut().take();
        }
        let answer = write();
        let failure = watch.and_then(|helpers| helpers.reported.borrow_mut().take());
        match failure {
            // As `_wp_admin_die_as_error()`: the message's tags stripped (`wp_strip_all_tags()`), entities kept.
            Some(ShellFailure::Died { message, status }) => Err(AdminError::Handler {
                code: format!("{prefix}_write_died"),
                message: strip_tags(&message),
                status,
            }),
            Some(ShellFailure::Thrown { .. }) => Err(AdminError::Handler {
                code: format!("{prefix}_write_failed"),
                message: speedyspec_admin::text::WRITE_FAILED_MESSAGE.into(),
                status: 500,
            }),
            None => answer,
        }
    }
    /// Not used by this area's routes.
    fn without_posted_body(
        &self,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
}

fn strip_tags(html: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => text.push(c),
            _ => {}
        }
    }
    text
}

/// `wp_admin_bulk_in_screen()`: each run, answering `outcome`.
pub struct FakeBulk {
    pub runs: RefCell<Vec<BulkRun>>,
    pub outcome: RefCell<BulkOutcome>,
    /// The error the run answers instead (the scope's, when the screen could not be entered).
    pub error: RefCell<Option<AdminError>>,
}

impl Default for FakeBulk {
    fn default() -> Self {
        FakeBulk {
            runs: RefCell::new(Vec::new()),
            outcome: RefCell::new(BulkOutcome {
                result: Value::Bool(false),
                redirect: None,
            }),
            error: RefCell::new(None),
        }
    }
}

impl BulkActions for FakeBulk {
    fn run(
        &self,
        screen_id: &str,
        query: &BTreeMap<String, String>,
        args: &[Value],
    ) -> Result<BulkOutcome, AdminError> {
        self.runs
            .borrow_mut()
            .push((screen_id.to_owned(), query.clone(), args.to_vec()));
        match self.error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(self.outcome.borrow().clone()),
        }
    }
    /// Not used by this area's routes.
    fn in_screen(
        &self,
        _: &str,
        _: &[(String, String)],
        _: Option<&str>,
        _: &mut dyn FnMut(&dyn BulkHandlers) -> Result<Value, AdminError>,
    ) -> Result<speedyspec_admin_contracts::BulkRun, AdminError> {
        unimplemented!()
    }
}

/// `$_wp_admin_css_colors`' keys. `fails`: plugin code that fails while core's are registered, kept by `helpers`
/// (as the PHP adapter keeps it in the shell's helpers); the schemes are still answered.
pub struct FakeColorSchemes(
    pub RefCell<Vec<String>>,
    pub RefCell<Option<ShellFailure>>,
    pub RefCell<Option<Rc<FakeHelpers>>>,
);

impl Default for FakeColorSchemes {
    fn default() -> Self {
        FakeColorSchemes(
            RefCell::new(
                ["fresh", "light", "modern", "blue", "midnight"]
                    .map(String::from)
                    .to_vec(),
            ),
            RefCell::new(None),
            RefCell::new(None),
        )
    }
}

impl ColorSchemes for FakeColorSchemes {
    fn registered(&self) -> Vec<String> {
        if let Some(failure) = self.1.borrow_mut().take()
            && let Some(helpers) = self.2.borrow().as_ref()
        {
            helpers.fail(failure);
        }
        self.0.borrow().clone()
    }
}

/// `IS_PROFILE_PAGE`.
#[derive(Default)]
pub struct FakeProfilePage(pub Cell<Option<bool>>);

impl ProfilePage for FakeProfilePage {
    fn define(&self, own: bool) -> bool {
        match self.0.get() {
            None => {
                self.0.set(Some(own));
                true
            }
            Some(defined) => defined == own,
        }
    }
}

// ---- The users area ---------------------------------------------------------------------------------------------

/// The users that exist, by id; `fail` makes a lookup fail.
#[derive(Default)]
pub struct FakeUsers {
    pub users: RefCell<Vec<User>>,
    pub fail: Cell<bool>,
    /// Every lookup: the field and the value.
    pub lookups: RefCell<Vec<(UserField, Vec<u8>)>>,
}

impl FakeUsers {
    pub fn add(&self, id: i64, login: &str) {
        self.users.borrow_mut().push(User {
            id: UserId(id),
            login: login.as_bytes().to_vec(),
            pass: Redacted::new("$wp$hash"),
            nicename: login.as_bytes().to_vec(),
            email: format!("{login}@site.test").into_bytes(),
            url: Vec::new(),
            registered: b"2024-01-01 00:00:00".to_vec(),
            activation_key: Redacted::default(),
            status: 0,
            display_name: login.as_bytes().to_vec(),
            spam: None,
            deleted: None,
            extra: Vec::new(),
        });
    }
}

impl Users for FakeUsers {
    fn data_by(&self, _: &PhpValue, _: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        unimplemented!()
    }
    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        if self.fail.get() {
            return Err(UserError::Database("gone".into()));
        }
        self.lookups.borrow_mut().push((field, value.to_vec()));
        let users = self.users.borrow();
        Ok(match field {
            UserField::Id => {
                let id: i64 = std::str::from_utf8(value).unwrap().parse().unwrap();
                users.iter().find(|u| u.id.0 == id).cloned()
            }
            UserField::Email => users.iter().find(|u| u.email == value).cloned(),
            UserField::Login => users.iter().find(|u| u.login == value).cloned(),
            UserField::Slug => panic!("the users routes look no user up by slug"),
        })
    }
}

/// `wp_generate_password()`: answers `password`, recording each call's length and `special_chars`.
pub struct FakePasswords {
    pub password: RefCell<Result<PhpValue, String>>,
    pub calls: RefCell<Vec<(i64, bool)>>,
}

impl Default for FakePasswords {
    fn default() -> Self {
        FakePasswords {
            password: RefCell::new(Ok(PhpValue::Str(b"Gen3rated!Pass(word)24ch".to_vec()))),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl Passwords for FakePasswords {
    fn hash(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
    fn generate(&self, length: i64, special: bool) -> Result<PhpValue, UserError> {
        self.calls.borrow_mut().push((length, special));
        self.password.borrow().clone().map_err(UserError::Database)
    }
    fn rand(&self) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
}

/// `wp_insert_user()` and `wp_update_user()`, counting every write: `inserted` and `updated` hold each `userdata`
/// given; an insert answers `next_id`. `roles` is `get_editable_roles()` (role => capabilities); `emails` the emails
/// taken (email => owner); `logins` the logins taken; `invalid_logins` those `validate_username()` refuses.
pub struct FakeUserWrites {
    pub inserted: RefCell<Vec<PhpValue>>,
    pub updated: RefCell<Vec<PhpValue>>,
    pub next_id: Cell<i64>,
    pub roles: RefCell<Vec<(String, Vec<String>)>>,
    pub emails: RefCell<HashMap<String, i64>>,
    pub logins: RefCell<BTreeSet<String>>,
    pub invalid_logins: RefCell<BTreeSet<String>>,
    /// How many times `get_editable_roles()` was asked.
    pub roles_asked: Cell<usize>,
    /// Every `wp_delete_user()`: the user and who gets the content (`None` deletes it).
    pub deleted: RefCell<Vec<(i64, Option<i64>)>>,
}

impl Default for FakeUserWrites {
    fn default() -> Self {
        FakeUserWrites {
            inserted: RefCell::new(Vec::new()),
            updated: RefCell::new(Vec::new()),
            next_id: Cell::new(7),
            roles: RefCell::new(vec![
                (
                    "administrator".into(),
                    vec!["promote_users".into(), "edit_users".into()],
                ),
                ("editor".into(), vec!["edit_posts".into()]),
                ("subscriber".into(), vec!["read".into()]),
            ]),
            emails: RefCell::new(HashMap::from([
                ("admin@site.test".to_owned(), 1),
                ("editor@site.test".to_owned(), 2),
            ])),
            logins: RefCell::new(BTreeSet::from(["admin".to_owned(), "editor".to_owned()])),
            invalid_logins: RefCell::new(BTreeSet::new()),
            roles_asked: Cell::new(0),
            deleted: RefCell::new(Vec::new()),
        }
    }
}

impl FakeUserWrites {
    /// Every write, inserts and updates.
    pub fn writes(&self) -> usize {
        self.inserted.borrow().len() + self.updated.borrow().len()
    }
}

/// `$userdata[ $name ]` as text, `None` when it is not set.
pub fn field(userdata: &PhpValue, name: &str) -> Option<String> {
    let PhpValue::Array(entries) = userdata else {
        panic!("userdata is an array: {userdata:?}")
    };
    entries.iter().find_map(|(k, v)| match (k, v) {
        (PhpKey::Str(k), PhpValue::Str(v)) if k == name.as_bytes() => {
            Some(String::from_utf8_lossy(v).into_owned())
        }
        (PhpKey::Str(k), PhpValue::Int(v)) if k == name.as_bytes() => Some(v.to_string()),
        _ => None,
    })
}

fn php_text(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        other => panic!("a string: {other:?}"),
    }
}

impl UserWrites for FakeUserWrites {
    fn insert_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        self.inserted.borrow_mut().push(userdata.clone());
        Ok(Ok(self.next_id.get()))
    }
    fn update_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        self.updated.borrow_mut().push(userdata.clone());
        Ok(Ok(field(userdata, "ID").unwrap().parse().unwrap()))
    }
    fn create_user(
        &self,
        _: &PhpValue,
        _: &PhpValue,
        _: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        unimplemented!()
    }
    fn delete_user(&self, id: &PhpValue, reassign: &PhpValue) -> Result<bool, UserError> {
        let PhpValue::Int(id) = id else {
            panic!("wp_delete_user() is given an int: {id:?}")
        };
        let reassign = match reassign {
            PhpValue::Null => None,
            PhpValue::Int(to) => Some(*to),
            other => panic!("the reassign is an int or null: {other:?}"),
        };
        self.deleted.borrow_mut().push((*id, reassign));
        Ok(true)
    }
    fn editable_roles(&self) -> Result<HookValue, UserError> {
        use speedyspec_wp_hooks_contracts::{HookValue as Php, Key};
        self.roles_asked.set(self.roles_asked.get() + 1);
        Ok(Php::Array(
            self.roles
                .borrow()
                .iter()
                .map(|(name, caps)| {
                    let caps = caps
                        .iter()
                        .map(|c| (Key::Str(c.clone()), Php::Bool(true)))
                        .collect();
                    (
                        Key::Str(name.clone()),
                        Php::Array(vec![
                            (Key::Str("name".into()), Php::Str(name.to_uppercase())),
                            (Key::Str("capabilities".into()), Php::Array(caps)),
                        ]),
                    )
                })
                .collect(),
        ))
    }
    fn username_exists(&self, login: &PhpValue) -> Result<HookValue, UserError> {
        Ok(HookValue::Bool(
            self.logins.borrow().contains(&php_text(login)),
        ))
    }
    fn email_exists(&self, email: &PhpValue) -> Result<HookValue, UserError> {
        Ok(match self.emails.borrow().get(&php_text(email)) {
            Some(owner) => HookValue::Int(*owner),
            None => HookValue::Bool(false),
        })
    }
    fn validate_username(&self, login: &PhpValue) -> Result<HookValue, UserError> {
        Ok(HookValue::Bool(
            !self.invalid_logins.borrow().contains(&php_text(login)),
        ))
    }
    fn register_new_user(&self, _: &PhpValue, _: &PhpValue) -> Result<HookValue, UserError> {
        unimplemented!()
    }
    fn send_new_user_notifications(&self, _: &PhpValue, _: &PhpValue) -> Result<(), UserError> {
        unimplemented!()
    }
    fn send_confirmation_on_profile_email(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
    fn new_user_email_admin_notice(&self) -> Result<(), UserError> {
        unimplemented!()
    }
    fn register_persisted_preferences_meta(&self) -> Result<(), UserError> {
        unimplemented!()
    }
}

/// `get_users()`: each call's arguments, answering the ids of `site_users` for a `fields => ID` query and `found` for
/// every other (`found` as `(login, email)` rows, objects as `get_users()` gives them); `fail` makes it fail.
#[derive(Default)]
pub struct FakeUserQueries {
    pub calls: RefCell<Vec<PhpValue>>,
    pub site_users: RefCell<Vec<i64>>,
    pub found: RefCell<Vec<(String, String)>>,
    pub fail: Cell<bool>,
}

impl UserQueries for FakeUserQueries {
    fn fill_query_vars(&self, _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
    fn prepare_query(
        &self,
        _: &mut UserQueryState,
        _: &HookValue,
        _: &PhpValue,
    ) -> Result<(), UserError> {
        unimplemented!()
    }
    fn query(&self, _: &mut UserQueryState, _: &HookValue) -> Result<(), UserError> {
        unimplemented!()
    }
    fn get_search_sql(
        &self,
        _: &PhpValue,
        _: &PhpValue,
        _: &PhpValue,
    ) -> Result<Vec<u8>, UserError> {
        unimplemented!()
    }
    fn parse_orderby(&self, _: &mut UserQueryState, _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
    fn get_users(&self, args: &PhpValue) -> Result<HookValue, UserError> {
        use speedyspec_wp_hooks_contracts::Key;
        self.calls.borrow_mut().push(args.clone());
        if self.fail.get() {
            return Err(UserError::Database("gone".into()));
        }
        if field(args, "fields").as_deref() == Some("ID") {
            return Ok(HookValue::Array(
                self.site_users
                    .borrow()
                    .iter()
                    .enumerate()
                    .map(|(i, id)| (Key::Int(i as i64), HookValue::Int(*id)))
                    .collect(),
            ));
        }
        Ok(HookValue::Array(
            self.found
                .borrow()
                .iter()
                .enumerate()
                .map(|(i, (login, email))| {
                    // A `WP_User`: its row is in `data`.
                    let row = PhpValue::Object {
                        class: "stdClass".into(),
                        properties: vec![
                            (
                                PhpKey::Str(b"user_login".to_vec()),
                                PhpValue::Str(login.clone().into_bytes()),
                            ),
                            (
                                PhpKey::Str(b"user_email".to_vec()),
                                PhpValue::Str(email.clone().into_bytes()),
                            ),
                        ],
                    };
                    let user = PhpValue::Object {
                        class: "WP_User".into(),
                        properties: vec![(PhpKey::Str(b"data".to_vec()), row)],
                    };
                    (
                        Key::Int(i as i64),
                        speedyspec_php_serialize::to_hook_value(&user),
                    )
                })
                .collect(),
        ))
    }
}

/// The super admins.
#[derive(Default)]
pub struct FakeCapabilities {
    pub super_admins: RefCell<Vec<i64>>,
}

impl Capabilities for FakeCapabilities {
    fn map_meta_cap(
        &self,
        _: &PhpValue,
        _: &PhpValue,
        _: &[HookValue],
    ) -> Result<HookValue, UserError> {
        unimplemented!()
    }
    fn is_super_admin(&self, user: &PhpValue) -> Result<bool, UserError> {
        let PhpValue::Int(user) = user else {
            panic!("a user id: {user:?}")
        };
        Ok(self.super_admins.borrow().contains(user))
    }
}

/// `wp_mail()`: each mail sent (to, subject, message), answering `sent`.
pub struct FakeMailer {
    pub sent: RefCell<Vec<(PhpValue, PhpValue, PhpValue)>>,
    pub answer: Cell<bool>,
}

impl Default for FakeMailer {
    fn default() -> Self {
        FakeMailer {
            sent: RefCell::new(Vec::new()),
            answer: Cell::new(true),
        }
    }
}

impl Mailer for FakeMailer {
    fn mail(
        &self,
        to: &PhpValue,
        subject: &PhpValue,
        message: &PhpValue,
        _: &PhpValue,
    ) -> Result<HookValue, UserError> {
        self.sent
            .borrow_mut()
            .push((to.clone(), subject.clone(), message.clone()));
        Ok(HookValue::Bool(self.answer.get()))
    }
}

/// `WP_User::set_role()`: each user's new role.
#[derive(Default)]
pub struct FakeRoleWrites {
    pub set: RefCell<Vec<(i64, String)>>,
}

impl RoleWrites for FakeRoleWrites {
    fn set_role(&self, user: UserId, role: &str) -> Result<(), UserError> {
        self.set.borrow_mut().push((user.0, role.to_owned()));
        Ok(())
    }
}

/// `WP_Session_Tokens`: each destroy (user, the kept session or `None` for all).
#[derive(Default)]
pub struct FakeSessions {
    pub destroyed: RefCell<Vec<(i64, Option<String>)>>,
}

impl UserSessions for FakeSessions {
    fn destroy_others(&self, user: UserId, keep: &str) -> Result<(), UserError> {
        self.destroyed
            .borrow_mut()
            .push((user.0, Some(keep.to_owned())));
        Ok(())
    }
    fn destroy_all(&self, user: UserId) -> Result<(), UserError> {
        self.destroyed.borrow_mut().push((user.0, None));
        Ok(())
    }
}

/// The application passwords, by user: `available()` and `available_for_user()` answer `available` and `for_user`;
/// `create()` answers `create_error` when set, otherwise [`APP_PASSWORD`], and stores the new item in `list`;
/// `validate_authorize()` checks as `wp_is_authorize_application_password_request_valid()` does on a site whose
/// environment is not `local`, with no plugin filter or action.
#[derive(Default)]
pub struct FakeAppPasswords {
    pub available: Cell<bool>,
    pub for_user: Cell<bool>,
    pub list: RefCell<HashMap<i64, Vec<ApplicationPassword>>>,
    /// Each create: the user, the name and the application ID.
    pub created: RefCell<Vec<(i64, String, String)>>,
    pub create_error: RefCell<Option<UserWriteError>>,
    /// Each request checked, and its user.
    pub validated: RefCell<Vec<(AuthorizeRequest, i64)>>,
}

/// The password `FakeAppPasswords::create()` makes.
pub const APP_PASSWORD: &str = "abcdABCD1234efghEFGH5678";

/// One `WP_Error` code and message.
pub fn wp_error(code: &str, message: &str) -> UserWriteError {
    UserWriteError {
        code: code.to_owned(),
        message: message.to_owned(),
        data: PhpValue::Null,
    }
}

/// `wp_is_authorize_application_redirect_url_valid()`, not local, the bad protocols unfiltered.
fn redirect_url_error(url: &str) -> Option<UserWriteError> {
    if url.is_empty() {
        return None;
    }
    let format = || {
        Some(wp_error(
            "invalid_redirect_url_format",
            "Invalid URL format.",
        ))
    };
    let Some((scheme, rest)) = url.split_once(':') else {
        return format();
    };
    let scheme_ok = scheme
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic())
        && scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    if !scheme_ok {
        return format();
    }
    let host = rest
        .strip_prefix("//")
        .map(|r| r.split(['/', '?', '#']).next().unwrap_or(""))
        .unwrap_or("");
    let scheme = scheme.to_ascii_lowercase();
    if host.is_empty() || ["javascript", "data"].contains(&scheme.as_str()) {
        return format();
    }
    let loopback = ["127.0.0.1", "[::1]"].contains(&host.to_ascii_lowercase().as_str());
    if scheme == "http" && !loopback {
        return Some(wp_error(
            "invalid_redirect_scheme",
            "The URL must be served over a secure connection.",
        ));
    }
    None
}

/// `wp_is_uuid( $uuid )`.
fn is_uuid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12])
        && parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

impl ApplicationPasswords for FakeAppPasswords {
    fn available(&self) -> Result<bool, UserError> {
        Ok(self.available.get())
    }
    fn available_for_user(&self, _: UserId) -> Result<bool, UserError> {
        Ok(self.for_user.get())
    }
    fn list(&self, user: UserId) -> Result<Vec<ApplicationPassword>, UserError> {
        Ok(self.list.borrow().get(&user.0).cloned().unwrap_or_default())
    }
    fn create(
        &self,
        user: UserId,
        name: &str,
        app_id: &str,
    ) -> Result<Result<NewApplicationPassword, UserWriteError>, UserError> {
        self.created
            .borrow_mut()
            .push((user.0, name.to_owned(), app_id.to_owned()));
        if let Some(error) = self.create_error.borrow().clone() {
            return Ok(Err(error));
        }
        let item = ApplicationPassword {
            uuid: format!("uuid-{}", self.created.borrow().len()),
            app_id: app_id.to_owned(),
            name: name.to_owned(),
            created: 1_700_000_000,
            last_used: None,
            last_ip: None,
        };
        self.list
            .borrow_mut()
            .entry(user.0)
            .or_default()
            .push(item.clone());
        Ok(Ok(NewApplicationPassword {
            password: Redacted::new(APP_PASSWORD),
            item,
        }))
    }
    fn chunk(&self, password: &Redacted) -> Redacted {
        // trim( chunk_split( $raw_password, 4, ' ' ) )
        let text = String::from_utf8_lossy(password.expose()).into_owned();
        let chars: Vec<char> = text.chars().collect();
        Redacted::new(
            chars
                .chunks(4)
                .map(|c| c.iter().collect::<String>())
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
    fn validate_authorize(
        &self,
        request: &AuthorizeRequest,
        user: UserId,
    ) -> Result<Vec<UserWriteError>, UserError> {
        self.validated.borrow_mut().push((request.clone(), user.0));
        let mut errors: Vec<UserWriteError> = [&request.success_url, &request.reject_url]
            .into_iter()
            .filter_map(|url| redirect_url_error(url))
            .collect();
        if !request.app_id.is_empty() && !is_uuid(&request.app_id) {
            errors.push(wp_error(
                "invalid_app_id",
                "The application ID must be a UUID.",
            ));
        }
        Ok(errors)
    }
}

/// `retrieve_password()`: each login asked for; answers `error` when set.
#[derive(Default)]
pub struct FakeReset {
    pub asked: RefCell<Vec<String>>,
    pub error: RefCell<Option<UserWriteError>>,
}

impl PasswordReset for FakeReset {
    fn retrieve_password(&self, login: &str) -> Result<Result<(), UserWriteError>, UserError> {
        self.asked.borrow_mut().push(login.to_owned());
        Ok(match self.error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        })
    }
}

// ---- The sites area ---------------------------------------------------------------------------------------------

/// Each user's sites; each removal.
#[derive(Default)]
pub struct FakeMembership {
    pub members: RefCell<HashMap<i64, Vec<u64>>>,
    pub removed: RefCell<Vec<(i64, u64)>>,
    /// Every `add_existing_user_to_blog()`: the user and the role.
    pub added: RefCell<Vec<(i64, String)>>,
    /// The `WP_Error` code `add_existing_user_to_blog()` answers, when it fails.
    pub add_error: RefCell<Option<SiteError>>,
    pub large: Cell<bool>,
}

impl SiteMembership for FakeMembership {
    fn is_member(&self, user: UserId, blog: u64) -> Result<bool, UserError> {
        Ok(self
            .members
            .borrow()
            .get(&user.0)
            .is_some_and(|b| b.contains(&blog)))
    }
    fn blogs_of_user(&self, user: UserId) -> Result<Vec<u64>, UserError> {
        Ok(self
            .members
            .borrow()
            .get(&user.0)
            .cloned()
            .unwrap_or_default())
    }
    fn remove_from_blog(&self, user: UserId, blog: u64) -> Result<bool, UserError> {
        self.removed.borrow_mut().push((user.0, blog));
        Ok(true)
    }
    fn add_existing(&self, user: UserId, role: &str) -> Result<Result<(), SiteError>, UserError> {
        self.added.borrow_mut().push((user.0, role.to_owned()));
        Ok(match self.add_error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        })
    }
    fn is_large_network_users(&self) -> Result<bool, UserError> {
        Ok(self.large.get())
    }
}

/// Network signups: `errors` is what `wpmu_validate_user_signup()` finds; each signup (login, email, blog, role) and
/// activation key are recorded; an activation answers `activated` (the new user); `fail` makes the signup fail as a
/// database would.
pub struct FakeSignups {
    pub errors: RefCell<Vec<SiteError>>,
    pub validated: RefCell<Vec<(String, String)>>,
    pub signed_up: RefCell<Vec<(String, String, u64, String)>>,
    pub activated: RefCell<Vec<String>>,
    pub activates: Cell<i64>,
    pub fail: Cell<bool>,
}

impl Default for FakeSignups {
    fn default() -> Self {
        FakeSignups {
            errors: RefCell::new(Vec::new()),
            validated: RefCell::new(Vec::new()),
            signed_up: RefCell::new(Vec::new()),
            activated: RefCell::new(Vec::new()),
            activates: Cell::new(9),
            fail: Cell::new(false),
        }
    }
}

impl Signups for FakeSignups {
    fn validate_user(&self, login: &str, email: &str) -> Result<SignupCheck, UserError> {
        self.validated
            .borrow_mut()
            .push((login.to_owned(), email.to_owned()));
        Ok(SignupCheck {
            login: login.to_owned(),
            email: email.to_owned(),
            errors: self.errors.borrow().clone(),
        })
    }
    fn signup_user(
        &self,
        login: &str,
        email: &str,
        blog: u64,
        role: &str,
    ) -> Result<(), UserError> {
        if self.fail.get() {
            return Err(UserError::Database("gone".into()));
        }
        self.signed_up.borrow_mut().push((
            login.to_owned(),
            email.to_owned(),
            blog,
            role.to_owned(),
        ));
        Ok(())
    }
    fn activation_key(&self, login: &str, _: &str) -> Result<Option<String>, UserError> {
        Ok(Some(format!("key-{login}")))
    }
    fn activate(&self, key: &str) -> Result<Result<UserId, SiteError>, UserError> {
        self.activated.borrow_mut().push(key.to_owned());
        Ok(Ok(UserId(self.activates.get())))
    }
}

/// Language packs: each download, answering the locale.
#[derive(Default)]
pub struct FakeLanguagePacks {
    pub downloads: RefCell<Vec<String>>,
}

impl LanguagePacks for FakeLanguagePacks {
    fn can_install(&self) -> Result<bool, UserError> {
        Ok(true)
    }
    fn download(&self, locale: &str) -> Result<Option<String>, UserError> {
        self.downloads.borrow_mut().push(locale.to_owned());
        Ok(Some(locale.to_owned()))
    }
}

/// The locale switching: each switch (the user) and restore, answering `switched`.
#[derive(Default)]
pub struct FakeLocales {
    pub switched: RefCell<Vec<i64>>,
    pub restored: Cell<usize>,
    pub answer: Cell<bool>,
}

impl Locales for FakeLocales {
    fn switch_to_user_locale(&self, user_id: i64) -> Result<bool, UserError> {
        self.switched.borrow_mut().push(user_id);
        Ok(self.answer.get())
    }
    fn restore_previous_locale(&self) -> Result<(), UserError> {
        self.restored.set(self.restored.get() + 1);
        Ok(())
    }
    fn available_languages(&self) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
}

// ---- The world --------------------------------------------------------------------------------------------------

/// Every port, faked. Users 1 (`admin`) and 2 (`editor`) exist; nothing is granted; the area ports are bound except
/// those the tests unbind.
pub struct World {
    pub identity: Rc<FakeIdentity>,
    pub meta: Rc<FakeMeta>,
    pub options: Rc<FakeOptions>,
    pub helpers: Rc<FakeHelpers>,
    pub hooks: Rc<FakeHooks>,
    pub people: Rc<FakePeople>,
    pub form_hooks: Rc<FakeFormHooks>,
    pub scope: Rc<FakeWriteScope>,
    pub bulk: Rc<FakeBulk>,
    pub color_schemes: Rc<FakeColorSchemes>,
    pub profile_page: Rc<FakeProfilePage>,
    pub current_session: Option<String>,
    pub multisite: bool,
    pub current_blog: u64,
    pub users: Option<Rc<FakeUsers>>,
    pub writes: Option<Rc<FakeUserWrites>>,
    pub queries: Option<Rc<FakeUserQueries>>,
    pub capabilities: Option<Rc<FakeCapabilities>>,
    pub passwords: Option<Rc<FakePasswords>>,
    pub mailer: Option<Rc<FakeMailer>>,
    pub role_writes: Option<Rc<FakeRoleWrites>>,
    pub sessions: Option<Rc<FakeSessions>>,
    pub app_passwords: Option<Rc<FakeAppPasswords>>,
    pub reset: Option<Rc<FakeReset>>,
    pub membership: Option<Rc<FakeMembership>>,
    pub signups: Option<Rc<FakeSignups>>,
    pub language_packs: Option<Rc<FakeLanguagePacks>>,
    pub locales: Option<Rc<FakeLocales>>,
}

impl World {
    pub fn new() -> World {
        let users = FakeUsers::default();
        users.add(1, "admin");
        users.add(2, "editor");
        let helpers: Rc<FakeHelpers> = Rc::default();
        let scope: Rc<FakeWriteScope> = Rc::default();
        *scope.watch.borrow_mut() = Some(helpers.clone());
        let color_schemes: Rc<FakeColorSchemes> = Rc::default();
        *color_schemes.2.borrow_mut() = Some(helpers.clone());
        // A site installed after 3.6: no contact methods of core's.
        let options: Rc<FakeOptions> = Rc::default();
        options
            .values
            .borrow_mut()
            .insert("initial_db_version".into(), HookValue::Int(60421));
        World {
            identity: Rc::default(),
            meta: Rc::default(),
            options,
            helpers,
            hooks: Rc::default(),
            people: Rc::default(),
            form_hooks: Rc::default(),
            scope,
            bulk: Rc::default(),
            color_schemes,
            profile_page: Rc::default(),
            current_session: Some("session-verifier".into()),
            multisite: false,
            current_blog: 1,
            users: Some(Rc::new(users)),
            writes: Some(Rc::default()),
            queries: Some(Rc::default()),
            capabilities: Some(Rc::default()),
            passwords: Some(Rc::default()),
            mailer: Some(Rc::default()),
            role_writes: Some(Rc::default()),
            sessions: Some(Rc::default()),
            app_passwords: Some(Rc::default()),
            reset: Some(Rc::default()),
            membership: Some(Rc::default()),
            signups: Some(Rc::default()),
            language_packs: Some(Rc::default()),
            locales: Some(Rc::default()),
        }
    }

    /// Grants `capabilities` to every signed-in caller.
    pub fn grant(&self, capabilities: &[&str]) {
        self.identity
            .granted
            .borrow_mut()
            .extend(capabilities.iter().map(|c| (*c).to_owned()));
    }

    /// Refuses `capability` for `user`, whatever is granted.
    pub fn deny(&self, capability: &str, user: i64) {
        self.identity
            .denied
            .borrow_mut()
            .insert((capability.to_owned(), user));
    }

    /// Lets `edit_user` pass for `users`.
    pub fn editable(&self, users: &[i64]) {
        self.identity.editable.borrow_mut().extend(users);
    }

    pub fn ports(&self) -> UsersPorts {
        UsersPorts {
            identity: self.identity.clone(),
            meta: self.meta.clone(),
            options: self.options.clone(),
            helpers: self.helpers.clone(),
            hooks: self.hooks.clone(),
            text: self.helpers.clone(),
            people: self.people.clone(),
            form_hooks: self.form_hooks.clone(),
            writes_scope: self.scope.clone(),
            bulk: self.bulk.clone(),
            color_schemes: self.color_schemes.clone(),
            profile_page: self.profile_page.clone(),
            current_session: self.current_session.clone(),
            multisite: self.multisite,
            current_blog: self.current_blog,
            users: self.users.clone().map(|p| p as Rc<dyn Users>),
            writes: self.writes.clone().map(|p| p as Rc<dyn UserWrites>),
            queries: self.queries.clone().map(|p| p as Rc<dyn UserQueries>),
            capabilities: self.capabilities.clone().map(|p| p as Rc<dyn Capabilities>),
            passwords: self.passwords.clone().map(|p| p as Rc<dyn Passwords>),
            mailer: self.mailer.clone().map(|p| p as Rc<dyn Mailer>),
            role_writes: self.role_writes.clone().map(|p| p as Rc<dyn RoleWrites>),
            sessions: self.sessions.clone().map(|p| p as Rc<dyn UserSessions>),
            app_passwords: self
                .app_passwords
                .clone()
                .map(|p| p as Rc<dyn ApplicationPasswords>),
            reset: self.reset.clone().map(|p| p as Rc<dyn PasswordReset>),
            membership: self.membership.clone().map(|p| p as Rc<dyn SiteMembership>),
            signups: self.signups.clone().map(|p| p as Rc<dyn Signups>),
            language_packs: self
                .language_packs
                .clone()
                .map(|p| p as Rc<dyn LanguagePacks>),
            locales: self.locales.clone().map(|p| p as Rc<dyn Locales>),
        }
    }

    /// Every route the registrar registers.
    pub fn routes(self: &Rc<Self>) -> Vec<AdminRoute> {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        users_registrar(Rc::new(move || world.ports()))(&MemoryPageRegistry::new(), &routes);
        routes.routes()
    }

    /// Calls route `name` with `method` as `user`, with a JSON-like `body` and the route's `path_params`, as the REST
    /// transport would: a plain route through its handler, an operation through `users_operations`. An error is
    /// answered as WordPress's REST server would send it.
    pub fn call(
        self: &Rc<Self>,
        name: &str,
        method: RestMethod,
        user: Option<u64>,
        path_params: &[(&str, Value)],
        body: &[(&str, Value)],
    ) -> AdminReply {
        let route = self
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .unwrap_or_else(|| panic!("no route {name}"));
        assert_eq!(route.methods, vec![method], "{name}'s method");
        let handler = match &route.handler {
            RouteHandler::Plain(handler) => handler.clone(),
            RouteHandler::Operation(operation) => {
                let world = self.clone();
                users_operations(Rc::new(move || world.ports()))
                    .into_iter()
                    .find(|o| o.spec.name.as_str() == operation.as_str())
                    .unwrap_or_else(|| panic!("no operation {operation}"))
                    .handler
            }
        };
        let call = AdminCall {
            route: RouteName::new(name).unwrap(),
            method,
            path_params: path_params
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
            query: BTreeMap::new(),
            body: Value::Map(
                body.iter()
                    .map(|(k, v)| ((*k).to_owned(), v.clone()))
                    .collect(),
            ),
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        match handler.handle(&call) {
            Ok(reply) => reply,
            Err(error) => error_reply(error),
        }
    }
}

/// `error` as WordPress's REST server sends it.
pub fn error_reply(error: AdminError) -> AdminReply {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => AdminReply {
            status,
            body: Value::map([
                ("code", Value::from(code)),
                ("message", Value::from(message)),
                (
                    "data",
                    Value::map([("status", Value::Int(i64::from(status)))]),
                ),
            ]),
            headers: Vec::new(),
        },
        AdminError::Unavailable { area } => unavailable_reply(&area),
        other => panic!("not a route's error: {other:?}"),
    }
}

/// `reply`'s `code`, `message` and status.
pub fn refusal(reply: &AdminReply) -> (u16, String, String) {
    let text = |key: &str| match reply.body.get(key) {
        Some(Value::String(s)) => s.clone(),
        other => panic!("{key}: {other:?} in {:?}", reply.body),
    };
    (reply.status, text("code"), text("message"))
}

/// The area a 501 names.
pub fn area(reply: &AdminReply) -> String {
    assert_eq!(reply.status, 501, "{:?}", reply.body);
    match reply.body.get("data").and_then(|d| d.get("area")) {
        Some(Value::String(area)) => area.clone(),
        other => panic!("no area: {other:?}"),
    }
}

pub fn s(text: &str) -> Value {
    Value::from(text)
}
