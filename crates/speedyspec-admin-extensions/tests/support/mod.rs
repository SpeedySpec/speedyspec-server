//! A world of fakes for the extension routes: every area unbound until a test binds it, the WordPress helpers as
//! simple Rust (most return their input), a write runner that calls the write once, and hooks that record what fired.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_contracts::{
    AdminError, ClassicEnvironment, FormPost, ScreenEntry, ScreenScope,
};
use speedyspec_admin_extensions::{
    ExtError, ExtensionGuard, ExtensionHelpers, ExtensionPorts, GuardContext, GuardExitAnswer,
    Guarded, KsesList, RequestFiles, WriteRunner,
};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_upgrader_contracts::UploadedFile;
use speedyspec_wp_users_contracts::UserId;

pub const ADMIN: &str = "https://site.test/wp-admin/";

// ---- Identity ---------------------------------------------------------------------------------------------------

/// The capabilities each user has; a capability check is recorded.
#[derive(Default)]
pub struct FakeIdentity {
    pub caps: RefCell<HashMap<u64, Vec<String>>>,
    pub asked: RefCell<Vec<(Option<u64>, String)>>,
}

impl FakeIdentity {
    pub fn grant(&self, user: u64, cap: &str) {
        self.caps
            .borrow_mut()
            .entry(user)
            .or_default()
            .push(cap.to_owned());
    }
}

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        self.asked.borrow_mut().push((user, capability.to_owned()));
        user.is_some_and(|u| {
            self.caps
                .borrow()
                .get(&u)
                .is_some_and(|caps| caps.iter().any(|c| c == capability))
        })
    }
}

// ---- Options and metadata (no test of the foundation reaches them) ----------------------------------------------

pub struct UnusedOptions;

impl Options for UnusedOptions {
    fn get_option(&self, _: &str, _: Option<HookValue>) -> Result<HookValue, OptionsError> {
        unimplemented!()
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
    fn update_option(&self, _: &str, _: HookValue, _: HookValue) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

impl NetworkOptions for UnusedOptions {
    fn get_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        unimplemented!()
    }
    fn add_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_network_option(
        &self,
        _: Option<u64>,
        _: &str,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

pub struct UnusedMeta;

impl Metadata for UnusedMeta {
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

// ---- Hooks ------------------------------------------------------------------------------------------------------

/// Records every hook fired, `(hook, args)`, in order; filters return their first argument.
#[derive(Default)]
pub struct FakeHooks {
    pub fired: RefCell<Vec<(String, Vec<Value>)>>,
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        Ok(args.first().cloned().unwrap_or_default())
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

// ---- Helpers ----------------------------------------------------------------------------------------------------

/// The WordPress helpers: translations and sanitizers return their input, URLs resolve against [`ADMIN`], and a
/// test sets the failure the next `take_failure()` reports.
#[derive(Default)]
pub struct FakeHelpers {
    pub failure: RefCell<Option<ShellFailure>>,
    pub filters: RefCell<Vec<String>>,
    pub user: u64,
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        ADMIN.to_owned()
    }
    fn validate_redirect(&self, url: &str) -> String {
        if url.starts_with("https://site.test/") {
            url.to_owned()
        } else {
            String::new()
        }
    }
}

impl ExtensionHelpers for FakeHelpers {
    fn translate(&self, text: &str, _: Option<&str>) -> String {
        text.to_owned()
    }
    fn sanitize_key(&self, key: &str) -> String {
        key.to_ascii_lowercase()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect()
    }
    fn sanitize_text_field(&self, text: &str) -> String {
        text.trim().to_owned()
    }
    fn kses(&self, html: &str, _: &KsesList) -> String {
        html.to_owned()
    }
    fn esc_html(&self, text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    fn esc_url_raw(&self, url: &str, _: &[&str]) -> String {
        url.to_owned()
    }
    fn strip_all_tags(&self, html: &str) -> String {
        let mut text = String::new();
        let mut in_tag = false;
        for c in html.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => text.push(c),
                _ => {}
            }
        }
        text.trim().to_owned()
    }
    fn html_entity_decode(&self, text: &str) -> String {
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#039;", "'")
            .replace("&amp;", "&")
    }
    fn links_add_base_url(&self, html: &str, _: &str) -> String {
        html.to_owned()
    }
    fn links_add_target(&self, html: &str, _: &str) -> String {
        html.to_owned()
    }
    fn star_rating(&self, rating: f64, kind: &str, number: u64) -> String {
        format!("<stars {rating} {kind} {number}>")
    }
    fn human_time_diff(&self, from: i64) -> String {
        format!("{from} ago")
    }
    fn customize_url(&self, stylesheet: &str) -> String {
        format!("{ADMIN}customize.php?theme={stylesheet}")
    }
    fn nonce_url(&self, url: &str, action: &str) -> String {
        format!("{url}&_wpnonce=nonce-{action}")
    }
    fn admin_url_to(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
    }
    fn user_option_name(&self, option: &str) -> String {
        format!("wp_{option}")
    }
    fn wp_version(&self) -> String {
        "7.3".into()
    }
    fn php_version_compatible(&self, _: &str) -> bool {
        true
    }
    fn wp_version_compatible(&self, _: &str) -> bool {
        true
    }
    fn has_filter(&self, hook: &str) -> bool {
        self.filters.borrow().iter().any(|f| f == hook)
    }
    fn has_callbacks_except(&self, hook: &str, _: &[(&str, i64)]) -> bool {
        self.has_filter(hook)
    }
    fn current_user(&self) -> u64 {
        self.user
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

// ---- Writes, the guard, uploads and the classic screen ----------------------------------------------------------

/// Calls the write once and records `(prefix, record_redirects)`.
#[derive(Default)]
pub struct FakeWriteRunner {
    pub runs: RefCell<Vec<(String, bool)>>,
}

impl WriteRunner for FakeWriteRunner {
    fn run(
        &self,
        prefix: &str,
        record_redirects: bool,
        write: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Result<Value, ExtError> {
        self.runs
            .borrow_mut()
            .push((prefix.to_owned(), record_redirects));
        write()
    }
}

/// Runs the code as it is (nothing recorded, nothing caught); keeps the answers armed.
#[derive(Default)]
pub struct FakeGuard {
    pub armed: RefCell<Vec<(u16, Value)>>,
}

impl ExtensionGuard for FakeGuard {
    fn run(
        &self,
        _context: GuardContext,
        _exit_answer: GuardExitAnswer,
        run: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Guarded<Result<Value, ExtError>> {
        Guarded::Done(run())
    }

    fn redirected(&self) -> Option<String> {
        None
    }

    fn arm_answer(&self, status: u16, body: &Value) {
        self.armed.borrow_mut().push((status, body.clone()));
    }
}

/// `$_FILES`, by field.
#[derive(Default)]
pub struct FakeFiles {
    pub files: RefCell<HashMap<String, UploadedFile>>,
}

impl RequestFiles for FakeFiles {
    fn file(&self, field: &str) -> Option<UploadedFile> {
        self.files.borrow().get(field).cloned()
    }
}

pub struct UnusedClassic;

impl ClassicEnvironment for UnusedClassic {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

// ---- The world --------------------------------------------------------------------------------------------------

/// Every area unbound; the always-bound ports are the fakes above.
pub struct World {
    pub identity: Rc<FakeIdentity>,
    pub hooks: Rc<FakeHooks>,
    pub helpers: Rc<FakeHelpers>,
    pub writes: Rc<FakeWriteRunner>,
    pub files: Rc<FakeFiles>,
    pub multisite: bool,
}

impl World {
    pub fn new() -> World {
        World {
            identity: Rc::new(FakeIdentity::default()),
            hooks: Rc::new(FakeHooks::default()),
            helpers: Rc::new(FakeHelpers::default()),
            writes: Rc::new(FakeWriteRunner::default()),
            files: Rc::new(FakeFiles::default()),
            multisite: false,
        }
    }

    pub fn ports(&self) -> ExtensionPorts {
        ExtensionPorts {
            identity: self.identity.clone(),
            options: Rc::new(UnusedOptions),
            network_options: Rc::new(UnusedOptions),
            meta: Rc::new(UnusedMeta),
            hooks: self.hooks.clone(),
            helpers: self.helpers.clone(),
            writes: self.writes.clone(),
            guard: Rc::new(FakeGuard::default()),
            files: self.files.clone(),
            classic: Rc::new(UnusedClassic),
            screens: None,
            nonces: None,
            plugins: None,
            themes: None,
            filesystem: None,
            file_editor: None,
            upgrader: None,
            packages: None,
            update_checks: None,
            auto_updates: None,
            directory: None,
            multisite: self.multisite,
        }
    }
}

pub fn s(text: &str) -> Value {
    Value::from(text)
}
