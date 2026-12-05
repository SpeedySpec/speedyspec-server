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
use speedyspec_wp_filesystem_contracts::{
    Filesystem, FsConstants, FsContext, FsError, FsMethod, Resolved, Transports,
};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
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

/// The site's options in memory; every `update_option()` is recorded as `(name, value, autoload)`.
#[derive(Default)]
pub struct FakeOptions {
    pub values: RefCell<HashMap<String, HookValue>>,
    pub updates: RefCell<Vec<(String, HookValue, HookValue)>>,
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
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        self.updates
            .borrow_mut()
            .push((name.to_owned(), value.clone(), autoload));
        self.values.borrow_mut().insert(name.to_owned(), value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// A PHP array of string keys and string values, as an option holds it.
pub fn hook_strings(entries: &[(&str, &str)]) -> HookValue {
    HookValue::Array(
        entries
            .iter()
            .map(|(k, v)| (Key::Str((*k).to_owned()), HookValue::Str((*v).to_owned())))
            .collect(),
    )
}

// ---- The filesystem ---------------------------------------------------------------------------------------------

/// `get_filesystem_method()` answers `method`; the transports and constants are a test's; each call is recorded.
pub struct FakeFilesystem {
    pub method: RefCell<FsMethod>,
    pub transports: RefCell<Transports>,
    pub constants: RefCell<FsConstants>,
    pub calls: RefCell<Vec<String>>,
}

impl Default for FakeFilesystem {
    fn default() -> FakeFilesystem {
        FakeFilesystem {
            method: RefCell::new(FsMethod::FtpExt),
            transports: RefCell::new(Transports {
                ftp_ext: true,
                sockets: true,
                ssh2: false,
            }),
            constants: RefCell::new(FsConstants::default()),
            calls: RefCell::new(Vec::new()),
        }
    }
}

impl Filesystem for FakeFilesystem {
    fn method(&self, context: &FsContext, relaxed: bool) -> FsMethod {
        self.calls
            .borrow_mut()
            .push(format!("method {context:?} {relaxed}"));
        self.method.borrow().clone()
    }
    fn connect(&self, _: &Resolved, _: &FsContext, _: bool) -> Result<(), Option<FsError>> {
        self.calls.borrow_mut().push("connect".into());
        Ok(())
    }
    fn transports(&self) -> Transports {
        self.calls.borrow_mut().push("transports".into());
        *self.transports.borrow()
    }
    fn constants(&self) -> FsConstants {
        self.calls.borrow_mut().push("constants".into());
        self.constants.borrow().clone()
    }
}

// ---- Hooks ------------------------------------------------------------------------------------------------------

/// Records every hook fired, `(hook, args)`, in order; filters return their first argument, or the answer a test
/// set for the hook.
#[derive(Default)]
pub struct FakeHooks {
    pub fired: RefCell<Vec<(String, Vec<Value>)>>,
    pub answers: RefCell<HashMap<String, Value>>,
}

impl FakeHooks {
    /// The arguments of each firing of `hook`, in order.
    pub fn args_of(&self, hook: &str) -> Vec<Vec<Value>> {
        self.fired
            .borrow()
            .iter()
            .filter(|(h, _)| h == hook)
            .map(|(_, args)| args.clone())
            .collect()
    }
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        if let Some(answer) = self.answers.borrow().get(hook) {
            return Ok(answer.clone());
        }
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
        esc_html(text)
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
    pub options: Rc<FakeOptions>,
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
            options: Rc::new(FakeOptions::default()),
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
            options: self.options.clone(),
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

/// `esc_html()` as WordPress computes it (no filter): `wp_kses_normalize_entities()` (an `&` that starts no valid
/// reference becomes `&amp;`; a decimal reference is padded to three digits; a hexadecimal one is kept), then
/// `htmlspecialchars( ENT_QUOTES, double_encode = false )` (`<`, `>`, `"`, `'` as `&#039;`).
pub fn esc_html(text: &str) -> String {
    const NAMED: [&str; 6] = ["amp", "lt", "gt", "quot", "apos", "nbsp"];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = c.len_utf8();
        match c {
            '&' => {
                let body = &rest[1..];
                let reference = body.find(';').map(|end| &body[..end]);
                let kept = reference.and_then(|name| {
                    if let Some(digits) = name.strip_prefix('#')
                        && !digits.is_empty()
                        && digits.chars().all(|d| d.is_ascii_digit())
                    {
                        return Some(format!("&#{digits:0>3};"));
                    }
                    if let Some(hex) = name.strip_prefix("#x")
                        && !hex.is_empty()
                        && hex.chars().all(|d| d.is_ascii_hexdigit())
                    {
                        return Some(format!("&#x{hex};"));
                    }
                    NAMED.contains(&name).then(|| format!("&{name};"))
                });
                match kept {
                    Some(reference) => {
                        // The reference (its digits padded) replaces what it spans, `&` to `;`.
                        let spanned = body.find(';').expect("a reference ends with ;") + 2;
                        out.push_str(&reference);
                        rest = &rest[spanned..];
                        continue;
                    }
                    None => out.push_str("&amp;"),
                }
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            _ => out.push(c),
        }
        rest = &rest[len..];
    }
    out
}
