//! A world of fakes for the extension routes: every area unbound until a test binds it, the WordPress helpers as
//! simple Rust (most return their input), a write runner that calls the write once, and hooks that record what fired.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use speedyspec_admin::RedirectHelpers;
use speedyspec_admin_contracts::{
    AdminError, CapturedAssets, CapturedOutput, ClassicEnvironment, FormPost, Interrupted,
    ScreenEntry, ScreenScope,
};
use speedyspec_admin_extensions::{
    AnswerBuilders, BuilderEntry, BuilderFamily, BulkActions, BulkOutcome, ExtError,
    ExtensionGuard, ExtensionHelpers, ExtensionPorts, GuardContext, GuardExitAnswer, Guarded,
    KsesList, LoopbackCookies, RequestFiles, SubmenuItem, WriteRunner,
};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_extension_directory_contracts::{DirectoryError, ExtensionDirectory};
use speedyspec_wp_filesystem_contracts::{
    EditError, FileEdit, FileEditor, Filesystem, FsConstants, FsContext, FsError, FsMethod,
    LoopbackAuth, Resolved, Secret, Transports,
};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_plugins_contracts::{
    DeleteOutcome, PluginData, PluginError, PluginFile, Plugins,
};
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_themes_contracts::{ThemeData, ThemeDeleteOutcome, ThemeError, Themes};
use speedyspec_wp_updates_contracts::{AutoUpdates, ExtensionKind, UpdateChecks, UpdateCounts};
use speedyspec_wp_upgrader_contracts::{
    InstallOutcome, PackageError, PackageSource, StoredPackage, UpgradeOutcome, Upgrader,
    UpgraderError, UpgraderSkin, UploadedFile, UploadedPackages,
};
use speedyspec_wp_users_contracts::{Nonces, UserId};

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

    pub fn revoke(&self, user: u64, cap: &str) {
        if let Some(caps) = self.caps.borrow_mut().get_mut(&user) {
            caps.retain(|c| c != cap);
        }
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

/// The network's options, in the same map under `site:{name}`.
impl NetworkOptions for FakeOptions {
    fn get_network_option(
        &self,
        _: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.get_option(&format!("site:{name}"), default)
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
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        self.update_option(&format!("site:{name}"), value, HookValue::Null)
    }
    fn delete_network_option(&self, _: Option<u64>, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// A PHP list of strings, as an option holds it.
pub fn hook_list(items: &[&str]) -> HookValue {
    HookValue::Array(
        items
            .iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), HookValue::Str((*v).to_owned())))
            .collect(),
    )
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
    /// What `WP_Filesystem()` fails with (`Some(None)`: a plain `false`); it connects when unset.
    pub connect_error: RefCell<Option<Option<FsError>>>,
    /// What each `WP_Filesystem()` call was given.
    pub connected_with: RefCell<Vec<Resolved>>,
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
            connect_error: RefCell::new(None),
            connected_with: RefCell::new(Vec::new()),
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
    fn connect(
        &self,
        resolved: &Resolved,
        context: &FsContext,
        relaxed: bool,
    ) -> Result<(), Option<FsError>> {
        self.calls
            .borrow_mut()
            .push(format!("connect {context:?} {relaxed}"));
        self.connected_with.borrow_mut().push(resolved.clone());
        match self.connect_error.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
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
    /// Hooks whose callback throws.
    pub failing: RefCell<Vec<String>>,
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
        if self.failing.borrow().iter().any(|h| h == hook) {
            return Err(ShellFailure::Thrown {
                detail: format!("{hook} threw"),
            });
        }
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
    /// What `is_wp_version_compatible()` and `is_php_version_compatible()` refuse.
    pub incompatible: RefCell<Vec<String>>,
    /// Each `wp_kses()` call: the markup and its allowed list (`Debug`).
    pub kses_calls: RefCell<Vec<(String, String)>>,
    /// `validate_current_theme()` answers false.
    pub broken_theme: Cell<bool>,
    /// The classic `$submenu`, by parent.
    pub submenu: RefCell<HashMap<String, Vec<SubmenuItem>>>,
    /// The files under `wp-admin/` that exist.
    pub admin_files: RefCell<Vec<String>>,
    /// What `get_user_option()` answers (after its filter), by option.
    pub user_options: RefCell<HashMap<String, String>>,
    /// What `WP_Plugin_Dependencies::get_dependency_data()` holds, by slug: `(name, slug, version)`.
    pub dependencies: RefCell<Vec<(String, Dependency)>>,
    /// The named callbacks of a hook, `(callback, priority)`; a hook listed here answers `has_callbacks_except()` by
    /// them, any other by [`FakeHelpers::filters`].
    pub callbacks: RefCell<HashMap<String, Vec<(String, i64)>>>,
    /// The files under the plugins directory that exist (`plugin_file_exists()`, `plugin_is_file()`).
    pub plugin_files: RefCell<Vec<String>>,
    /// The folders under the plugins directory that exist (`plugin_file_exists()` only).
    pub plugin_folders: RefCell<Vec<String>>,
    /// `WP_PLUGIN_DIR` (`/var/www/wp-content/plugins` when empty).
    pub plugin_dir: RefCell<String>,
}

/// A dependency's `(name, slug, version)`.
pub type Dependency = (String, String, String);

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
    fn translate_plural(&self, single: &str, plural: &str, number: i64, _: Option<&str>) -> String {
        if number == 1 { single } else { plural }.to_owned()
    }
    fn esc_attr(&self, text: &str) -> String {
        esc_html(text)
    }
    fn sanitize_title(&self, title: &str) -> String {
        title.trim().to_ascii_lowercase().replace(' ', "-")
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
    fn kses(&self, html: &str, allowed: &KsesList) -> String {
        self.kses_calls
            .borrow_mut()
            .push((html.to_owned(), format!("{allowed:?}")));
        // As every allowed list does: a `<script>` element's tags go.
        html.replace("<script>", "").replace("</script>", "")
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
    fn strip_tags(&self, html: &str) -> String {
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
        text
    }
    fn strtotime(&self, time: &str) -> i64 {
        time.parse().unwrap_or(0)
    }
    fn plugin_dependency(&self, slug: &str) -> Option<(String, String, String)> {
        self.dependencies
            .borrow()
            .iter()
            .find(|(s, _)| s == slug)
            .map(|(_, data)| data.clone())
    }
    fn html_entity_decode(&self, text: &str) -> String {
        text.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#039;", "'")
            .replace("&amp;", "&")
    }
    /// A relative `href="…"` gets the base.
    fn links_add_base_url(&self, html: &str, base: &str) -> String {
        let mut out = String::new();
        let mut rest = html;
        while let Some(at) = rest.find("href=\"") {
            out.push_str(&rest[..at + 6]);
            rest = &rest[at + 6..];
            if !rest.contains("://") || rest.find("://") > rest.find('"') {
                out.push_str(base);
            }
        }
        out.push_str(rest);
        out
    }
    /// Every `<a ` gets the target.
    fn links_add_target(&self, html: &str, target: &str) -> String {
        html.replace("<a ", &format!("<a target=\"{target}\" "))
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
    fn user_option(&self, option: &str) -> String {
        self.user_options
            .borrow()
            .get(option)
            .cloned()
            .unwrap_or_default()
    }
    fn wp_version(&self) -> String {
        "7.3".into()
    }
    fn php_version(&self) -> String {
        "8.3.0".into()
    }
    fn php_version_compatible(&self, required: &str) -> bool {
        !self.incompatible.borrow().iter().any(|r| r == required)
    }
    fn wp_version_compatible(&self, required: &str) -> bool {
        !self.incompatible.borrow().iter().any(|r| r == required)
    }
    fn has_filter(&self, hook: &str) -> bool {
        self.filters.borrow().iter().any(|f| f == hook)
    }
    fn has_callbacks_except(&self, hook: &str, except: &[(&str, i64)]) -> bool {
        match self.callbacks.borrow().get(hook) {
            Some(callbacks) => callbacks
                .iter()
                .any(|(name, at)| !except.iter().any(|(known, p)| known == name && p == at)),
            None => self.has_filter(hook),
        }
    }
    fn current_user(&self) -> u64 {
        self.user
    }
    fn number_format_i18n(&self, number: f64) -> String {
        format!("{number}")
    }
    fn set_url_scheme(&self, url: &str) -> String {
        match url.strip_prefix("//") {
            Some(rest) => format!("https://{rest}"),
            None => url.to_owned(),
        }
    }
    fn home_url(&self) -> String {
        "https://site.test".into()
    }
    fn site_url(&self) -> String {
        "https://site.test".into()
    }
    fn esc_url(&self, url: &str) -> String {
        url.replace('&', "&#038;")
    }
    fn update_php_url(&self) -> String {
        "https://wordpress.org/support/update-php/".into()
    }
    fn update_php_annotation(&self, before: &str, after: &str) -> String {
        format!("{before}annotation{after}")
    }
    fn validate_current_theme(&self) -> bool {
        !self.broken_theme.get()
    }
    fn classic_submenu(&self, parent: &str) -> Option<Vec<SubmenuItem>> {
        self.submenu.borrow().get(parent).cloned()
    }
    fn menu_label(&self, label: &str) -> String {
        let label = label.split("<span").next().unwrap_or_default();
        self.strip_all_tags(label)
    }
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        None
    }
    fn plugin_file_exists(&self, file: &str) -> bool {
        self.plugin_is_file(file) || self.plugin_folders.borrow().iter().any(|f| f == file)
    }
    fn plugin_is_file(&self, file: &str) -> bool {
        self.plugin_files.borrow().iter().any(|f| f == file)
    }
    fn plugin_dir(&self) -> String {
        let dir = self.plugin_dir.borrow();
        if dir.is_empty() {
            "/var/www/wp-content/plugins".to_owned()
        } else {
            dir.clone()
        }
    }
    fn admin_file_exists(&self, file: &str) -> bool {
        self.admin_files.borrow().iter().any(|f| f == file)
    }
    fn network_admin_url_to(&self, path: &str) -> String {
        format!("{ADMIN}network/{path}")
    }
    fn theme_feature_list(&self) -> Vec<(String, Vec<(String, String)>)> {
        vec![
            (
                "Subject".into(),
                vec![
                    ("blog".into(), "Blog".into()),
                    ("news".into(), "News".into()),
                ],
            ),
            (
                "Layout".into(),
                vec![("grid-layout".into(), "Grid Layout".into())],
            ),
        ]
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

/// How the scripted guard ends the code it runs.
#[derive(Clone, Debug, PartialEq)]
pub enum GuardScript {
    /// The code runs and returns.
    Run,
    /// The code runs, then throws a PHP `Error`.
    Fatal,
    /// The code runs, then calls `exit` after redirecting to the address, if any.
    Exit(Option<String>),
}

/// Runs the code as it is, or as a test scripted it (a fatal error, an exit); records each run's context and exit
/// answer, and the answers armed. `redirected` is what [`ExtensionGuard::redirected`] gives.
#[derive(Default)]
pub struct FakeGuard {
    pub armed: RefCell<Vec<(u16, Value)>>,
    pub script: RefCell<Option<GuardScript>>,
    pub runs: RefCell<Vec<GuardContext>>,
    pub exit_answers: RefCell<Vec<GuardExitAnswer>>,
    pub redirected: RefCell<Option<String>>,
    /// The guard's calls in order: `guard:run`, `guard:arm`.
    pub log: RefCell<Vec<String>>,
}

impl ExtensionGuard for FakeGuard {
    fn run(
        &self,
        context: GuardContext,
        exit_answer: GuardExitAnswer,
        run: &mut dyn FnMut() -> Result<Value, ExtError>,
    ) -> Guarded<Result<Value, ExtError>> {
        self.runs.borrow_mut().push(context);
        self.exit_answers.borrow_mut().push(exit_answer);
        self.log.borrow_mut().push("guard:run".into());
        let script = self.script.borrow().clone().unwrap_or(GuardScript::Run);
        let result = run();
        match script {
            // As the PHP guard: a PHP `Error` the code threw is a fatal one, except while deactivating.
            GuardScript::Run
                if context != GuardContext::Deactivate
                    && result.as_ref().is_err_and(ExtError::is_php_error) =>
            {
                Guarded::Fatal {
                    message: "Call to undefined function boom()".into(),
                    kind: 1,
                }
            }
            GuardScript::Run => Guarded::Done(result),
            GuardScript::Fatal => Guarded::Fatal {
                message: "Call to undefined function boom()".into(),
                kind: 1,
            },
            GuardScript::Exit(redirected) => Guarded::Exited { redirected },
        }
    }

    fn redirected(&self) -> Option<String> {
        self.redirected.borrow().clone()
    }

    fn arm_answer(&self, status: u16, body: &Value) {
        self.log.borrow_mut().push("guard:arm".into());
        self.armed.borrow_mut().push((status, body.clone()));
    }
}

/// `wp_create_nonce()`: `nonce-{action}`.
#[derive(Default)]
pub struct FakeNonces {
    pub created: RefCell<Vec<String>>,
}

impl Nonces for FakeNonces {
    fn create(&self, action: &str) -> String {
        self.created.borrow_mut().push(action.to_owned());
        format!("nonce-{action}")
    }
    fn verify(&self, _: &str, _: &str) -> Option<u8> {
        unimplemented!()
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

/// The classic screen: entering is recorded (the screen ID), or refused as `screen` unbound; a captured action is
/// recorded in the hooks' firing order and prints what a test set for it.
pub struct FakeClassic {
    pub hooks: Rc<FakeHooks>,
    pub unbound: bool,
    pub entered: RefCell<Vec<String>>,
    /// Each entry as it was given.
    pub entries: RefCell<Vec<ScreenEntry>>,
    pub printed: RefCell<HashMap<String, String>>,
}

impl FakeClassic {
    pub fn new(hooks: Rc<FakeHooks>) -> FakeClassic {
        FakeClassic {
            hooks,
            unbound: false,
            entered: RefCell::new(Vec::new()),
            entries: RefCell::new(Vec::new()),
            printed: RefCell::new(HashMap::new()),
        }
    }
}

impl ClassicEnvironment for FakeClassic {
    fn enter(
        &self,
        entry: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        if self.unbound {
            return Err(AdminError::Unavailable {
                area: "screen".into(),
            });
        }
        self.entered.borrow_mut().push(entry.screen_id.clone());
        self.entries.borrow_mut().push(entry.clone());
        Ok(Box::new(FakeScope {
            hooks: self.hooks.clone(),
            printed: self.printed.borrow().clone(),
        }))
    }
}

struct FakeScope {
    hooks: Rc<FakeHooks>,
    printed: HashMap<String, String>,
}

impl ScreenScope for FakeScope {
    fn set_screen(&self) -> Result<(), AdminError> {
        Ok(())
    }
    fn do_action(&self, _: &str, _: &[Value]) -> Result<String, Interrupted> {
        unimplemented!()
    }
    fn capture_action(&self, hook: &str, args: &[Value], _: &[&str]) -> Vec<CapturedOutput> {
        self.hooks
            .fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        self.printed
            .get(hook)
            .map(|html| {
                vec![CapturedOutput {
                    html: html.clone(),
                    error: false,
                }]
            })
            .unwrap_or_default()
    }
    fn capture_action_stopping(
        &self,
        _: &str,
        _: &[Value],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        unimplemented!()
    }
    fn capture_assets(&self, _: &mut dyn FnMut()) -> CapturedAssets {
        unimplemented!()
    }
    fn call_page(&self, _: &str) -> Result<String, Interrupted> {
        unimplemented!()
    }
    fn exited(&self) -> bool {
        false
    }
}

/// The `screen` area bound: [`FakeClassic`] never calls it.
pub struct FakeScreens;

impl Screens for FakeScreens {
    fn set_current(
        &self,
        _: &str,
        _: &std::collections::BTreeMap<String, String>,
        _: &str,
    ) -> Result<ScreenInfo, String> {
        unimplemented!()
    }
    fn current(&self) -> Option<ScreenInfo> {
        unimplemented!()
    }
    fn restore(&self, _: Option<ScreenInfo>) {
        unimplemented!()
    }
    fn id_for_hook(&self, _: &str) -> String {
        unimplemented!()
    }
}

/// What a scripted bulk handler does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BulkHandler {
    /// Returns the location with this appended.
    Append(String),
    /// Returns something that is not a string.
    NotAString,
    /// Throws, or calls `wp_die()`: it fails alone, the location passes on unchanged.
    Fails,
    /// Calls `wp_redirect()` to the address: it stops there, the location passes on unchanged.
    Redirects(String),
    /// Calls `exit`.
    Exits,
}

/// The bulk handlers as the PHP adapter runs them, each isolated: every run is recorded in the hooks' firing order as
/// `handle_bulk_actions-plugins` with `(location, action, plugins)`, with the exit answer it was given.
#[derive(Default)]
pub struct FakeBulk {
    pub hooks: Rc<FakeHooks>,
    pub handlers: RefCell<Vec<BulkHandler>>,
    pub exit_answers: RefCell<Vec<GuardExitAnswer>>,
}

impl BulkActions for FakeBulk {
    fn run(
        &self,
        _: &dyn ScreenScope,
        location: &str,
        action: &str,
        plugins: &[String],
        exit_answer: GuardExitAnswer,
    ) -> BulkOutcome {
        self.hooks.fired.borrow_mut().push((
            "handle_bulk_actions-plugins".into(),
            vec![
                Value::from(location),
                Value::from(action),
                Value::List(plugins.iter().map(|p| Value::from(p.as_str())).collect()),
            ],
        ));
        self.exit_answers.borrow_mut().push(exit_answer);
        let mut outcome = BulkOutcome {
            location: Some(location.to_owned()),
            redirect: None,
            exited: false,
        };
        for handler in self.handlers.borrow().iter() {
            match handler {
                BulkHandler::Append(suffix) => {
                    if let Some(location) = &mut outcome.location {
                        location.push_str(suffix);
                    }
                }
                BulkHandler::NotAString => outcome.location = None,
                BulkHandler::Fails => {}
                BulkHandler::Redirects(to) => {
                    outcome.redirect.get_or_insert_with(|| to.clone());
                }
                BulkHandler::Exits => {
                    outcome.exited = true;
                    return outcome;
                }
            }
        }
        outcome
    }
}

/// The update checks: what the transients hold, and the counts; each call recorded.
#[derive(Default)]
pub struct FakeUpdateChecks {
    pub plugins: RefCell<Option<PhpValue>>,
    pub themes: RefCell<Option<PhpValue>>,
    pub counts: RefCell<UpdateCounts>,
    pub calls: RefCell<Vec<String>>,
}

impl UpdateChecks for FakeUpdateChecks {
    fn check_plugins(&self) {
        self.calls.borrow_mut().push("check_plugins".into());
    }
    fn check_themes(&self) {
        self.calls.borrow_mut().push("check_themes".into());
    }
    fn plugin_updates(&self) -> Option<PhpValue> {
        self.plugins.borrow().clone()
    }
    fn theme_updates(&self) -> Option<PhpValue> {
        self.themes.borrow().clone()
    }
    fn forget_plugin_updates(&self) {
        unimplemented!()
    }
    fn counts(&self) -> UpdateCounts {
        self.calls.borrow_mut().push("counts".into());
        *self.counts.borrow()
    }
}

/// Auto-updates on for both kinds unless a test turns them off.
pub struct FakeAutoUpdates {
    pub enabled: bool,
}

impl AutoUpdates for FakeAutoUpdates {
    fn enabled_for(&self, _: ExtensionKind) -> bool {
        self.enabled
    }
    fn message(&self, _: ExtensionKind) -> String {
        "Automatic update scheduled in 3 hours.".into()
    }
}

impl ClassicEnvironment for UnusedClassic {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

// ---- Answer builders, plugins and themes --------------------------------------------------------------------------

/// What the builders filter answers for a family.
pub type FilteredBuilders = Vec<(BuilderFamily, Vec<(String, BuilderEntry)>)>;

/// The builders filter: every call recorded as `(family, defaults)`; the answer is the defaults kept, or what a test
/// set for the family.
#[derive(Default)]
pub struct FakeAnswerBuilders {
    pub calls: RefCell<Vec<(BuilderFamily, Vec<String>)>>,
    pub answers: RefCell<FilteredBuilders>,
    pub failure: RefCell<Option<ShellFailure>>,
}

impl AnswerBuilders for FakeAnswerBuilders {
    fn filtered(
        &self,
        family: BuilderFamily,
        defaults: &[&str],
    ) -> Result<Vec<(String, BuilderEntry)>, ShellFailure> {
        self.calls
            .borrow_mut()
            .push((family, defaults.iter().map(|d| (*d).to_owned()).collect()));
        if let Some(failure) = self.failure.borrow_mut().take() {
            return Err(failure);
        }
        if let Some((_, answer)) = self.answers.borrow().iter().find(|(f, _)| *f == family) {
            return Ok(answer.clone());
        }
        Ok(defaults
            .iter()
            .map(|d| ((*d).to_owned(), BuilderEntry::Default((*d).to_owned())))
            .collect())
    }
}

/// The installed plugins and the active ones; each call is recorded.
#[derive(Default)]
pub struct FakePlugins {
    pub plugins: RefCell<Vec<PluginData>>,
    pub active: RefCell<Vec<String>>,
    pub calls: RefCell<Vec<String>>,
    /// What `activate()` and `resume()` answer (`Ok` when unset).
    pub fails: RefCell<Option<PluginError>>,
    /// The plugins whose `Network` header is set.
    pub network_only: RefCell<Vec<String>>,
    /// The plugins active for the whole network.
    pub network_active: RefCell<Vec<String>>,
    /// The plugins whose activation fails, by file (`fails` answers for every other one).
    pub fails_for: RefCell<Vec<(String, PluginError)>>,
    /// The plugins whose activation the guard ends on a fatal error (see [`FakeGuard`]'s script by plugin).
    pub fatal_for: RefCell<Vec<String>>,
    /// What `delete_plugins()` answers (`Deleted` when unset).
    pub delete_outcome: RefCell<Option<DeleteOutcome>>,
    /// The credentials each `delete_plugins()` call was given.
    pub deleted_with: RefCell<Vec<Resolved>>,
    /// `get_plugin_files()`, by plugin (only the plugin itself when unset).
    pub files_of: RefCell<HashMap<String, Vec<String>>>,
    /// What `wp_get_plugin_file_editable_extensions()` answers for every plugin.
    pub extensions: RefCell<Vec<String>>,
}

impl FakePlugins {
    pub fn install(&self, file: &str, name: &str) {
        self.plugins.borrow_mut().push(PluginData {
            file: file.into(),
            name: name.into(),
            version: "1.0".into(),
            description: format!("{name} does things."),
            author: "Acme".into(),
            title: name.into(),
            author_name: "Acme".into(),
            ..PluginData::default()
        });
    }
}

impl Plugins for FakePlugins {
    fn all(&self) -> Vec<PluginData> {
        self.calls.borrow_mut().push("all".into());
        self.plugins.borrow().clone()
    }
    fn in_folder(&self, folder: &str) -> Vec<PluginData> {
        self.calls.borrow_mut().push(format!("in_folder {folder}"));
        let prefix = format!("{}/", folder.trim_start_matches('/'));
        self.plugins
            .borrow()
            .iter()
            .filter(|p| p.file.starts_with(&prefix))
            .cloned()
            .collect()
    }
    fn data(&self, file: &PluginFile) -> PluginData {
        self.calls
            .borrow_mut()
            .push(format!("data {}", file.as_str()));
        self.plugins
            .borrow()
            .iter()
            .find(|p| p.file == file.as_str())
            .cloned()
            .unwrap_or_default()
    }
    fn validate(&self, file: &str) -> Result<PluginFile, PluginError> {
        if self.plugins.borrow().iter().any(|p| p.file == file) {
            return Ok(PluginFile::for_tests(file));
        }
        Err(PluginError {
            code: "plugin_not_found".into(),
            message: "Plugin file does not exist.".into(),
            data: PhpValue::Null,
        })
    }
    fn is_active(&self, file: &PluginFile) -> bool {
        self.active.borrow().iter().any(|a| a == file.as_str())
    }
    fn is_active_for_network(&self, file: &PluginFile) -> bool {
        self.network_active
            .borrow()
            .iter()
            .any(|n| n == file.as_str())
    }
    fn is_network_only(&self, file: &PluginFile) -> bool {
        self.network_only
            .borrow()
            .iter()
            .any(|n| n == file.as_str())
    }
    fn activate(&self, file: &PluginFile, network_wide: bool) -> Result<(), PluginError> {
        self.calls
            .borrow_mut()
            .push(format!("activate {} {network_wide}", file.as_str()));
        if let Some((_, error)) = self
            .fails_for
            .borrow()
            .iter()
            .find(|(f, _)| f == file.as_str())
        {
            return Err(error.clone());
        }
        if self.fatal_for.borrow().iter().any(|f| f == file.as_str()) {
            // As an adapter reports a PHP `Error` the plugin threw.
            return Err(PluginError {
                code: speedyspec_admin_extensions::PHP_ERROR_CODE.into(),
                message: "Call to undefined function boom()".into(),
                data: PhpValue::Null,
            });
        }
        if let Some(error) = self.fails.borrow().clone() {
            return Err(error);
        }
        self.active.borrow_mut().push(file.as_str().to_owned());
        Ok(())
    }
    fn deactivate(&self, files: &[PluginFile], network_wide: Option<bool>) {
        let names: Vec<&str> = files.iter().map(PluginFile::as_str).collect();
        self.calls
            .borrow_mut()
            .push(format!("deactivate {} {network_wide:?}", names.join(",")));
        self.active
            .borrow_mut()
            .retain(|a| !names.contains(&a.as_str()));
    }
    fn resume(&self, file: &PluginFile) -> Result<(), PluginError> {
        self.calls
            .borrow_mut()
            .push(format!("resume {}", file.as_str()));
        match self.fails.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    fn delete(&self, files: &[PluginFile], credentials: &Resolved) -> DeleteOutcome {
        let names: Vec<&str> = files.iter().map(PluginFile::as_str).collect();
        self.calls
            .borrow_mut()
            .push(format!("delete {}", names.join(",")));
        self.deleted_with.borrow_mut().push(credentials.clone());
        self.delete_outcome
            .borrow()
            .clone()
            .unwrap_or(DeleteOutcome::Deleted)
    }
    fn clean_cache(&self, clear_update_cache: bool) {
        self.calls
            .borrow_mut()
            .push(format!("clean_cache {clear_update_cache}"));
    }
    fn files(&self, plugin: &PluginFile) -> Vec<String> {
        self.calls
            .borrow_mut()
            .push(format!("files {}", plugin.as_str()));
        self.files_of
            .borrow()
            .get(plugin.as_str())
            .cloned()
            .unwrap_or_else(|| vec![plugin.as_str().to_owned()])
    }
    fn editable_extensions(&self, plugin: &PluginFile) -> Vec<String> {
        self.calls
            .borrow_mut()
            .push(format!("editable_extensions {}", plugin.as_str()));
        self.extensions.borrow().clone()
    }
}

/// The installed themes and the active one; each call is recorded.
#[derive(Default)]
pub struct FakeThemes {
    pub themes: RefCell<Vec<ThemeData>>,
    pub broken: RefCell<Vec<ThemeData>>,
    pub active: RefCell<String>,
    pub calls: RefCell<Vec<String>>,
    /// What `resume()` answers (`Ok` when unset).
    pub fails: RefCell<Option<ThemeError>>,
    /// What `validate_requirements()` answers (`Ok` when unset).
    pub requirements: RefCell<Option<ThemeError>>,
    /// Installed themes `all()` leaves out (they load with errors).
    pub hidden: RefCell<Vec<String>>,
    /// What `delete_theme()` answers (`Deleted` when unset).
    pub delete_outcome: RefCell<Option<ThemeDeleteOutcome>>,
    /// The credentials each `delete_theme()` call was given.
    pub deleted_with: RefCell<Vec<Resolved>>,
    /// The editable files of each theme, relative to its folder.
    pub editable: RefCell<HashMap<String, Vec<String>>>,
    /// `get_template()` (the active theme's own stylesheet when empty).
    pub template: RefCell<String>,
}

impl FakeThemes {
    pub fn install(&self, stylesheet: &str, name: &str, block: bool) {
        self.themes.borrow_mut().push(ThemeData {
            stylesheet: stylesheet.into(),
            template: stylesheet.into(),
            name: name.into(),
            is_allowed: true,
            is_block_theme: block,
            ..ThemeData::default()
        });
    }
}

impl Themes for FakeThemes {
    fn get(&self, stylesheet: &str) -> Option<ThemeData> {
        self.calls.borrow_mut().push(format!("get {stylesheet}"));
        self.themes
            .borrow()
            .iter()
            .find(|t| t.stylesheet == stylesheet)
            .cloned()
    }
    fn all(&self) -> Vec<ThemeData> {
        self.calls.borrow_mut().push("all".into());
        let hidden = self.hidden.borrow();
        self.themes
            .borrow()
            .iter()
            .filter(|t| !hidden.contains(&t.stylesheet))
            .cloned()
            .collect()
    }
    fn broken(&self) -> Vec<ThemeData> {
        self.calls.borrow_mut().push("broken".into());
        self.broken.borrow().clone()
    }
    fn stylesheet(&self) -> String {
        self.active.borrow().clone()
    }
    fn template(&self) -> String {
        let template = self.template.borrow();
        if template.is_empty() {
            self.active.borrow().clone()
        } else {
            template.clone()
        }
    }
    fn installed_folders(&self) -> Vec<String> {
        self.calls.borrow_mut().push("installed_folders".into());
        self.themes
            .borrow()
            .iter()
            .map(|t| t.stylesheet.clone())
            .collect()
    }
    fn validate_requirements(&self, stylesheet: &str) -> Result<(), ThemeError> {
        self.calls
            .borrow_mut()
            .push(format!("validate_requirements {stylesheet}"));
        match self.requirements.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    fn switch(&self, stylesheet: &str) -> Result<(), ThemeError> {
        self.calls.borrow_mut().push(format!("switch {stylesheet}"));
        Ok(())
    }
    fn resume(&self, stylesheet: &str, redirect: &str) -> Result<(), ThemeError> {
        self.calls
            .borrow_mut()
            .push(format!("resume {stylesheet} {redirect}"));
        match self.fails.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
    fn delete(&self, stylesheet: &str, credentials: &Resolved) -> ThemeDeleteOutcome {
        self.calls.borrow_mut().push(format!("delete {stylesheet}"));
        self.deleted_with.borrow_mut().push(credentials.clone());
        self.delete_outcome
            .borrow()
            .clone()
            .unwrap_or(ThemeDeleteOutcome::Deleted)
    }
    fn clean_cache(&self, clear_update_cache: bool) {
        self.calls
            .borrow_mut()
            .push(format!("clean_cache {clear_update_cache}"));
    }
    fn editable_files(&self, stylesheet: &str) -> Vec<String> {
        self.calls
            .borrow_mut()
            .push(format!("editable_files {stylesheet}"));
        self.editable
            .borrow()
            .get(stylesheet)
            .cloned()
            .unwrap_or_default()
    }
}

// ---- The upgrader -----------------------------------------------------------------------------------------------

/// `bulk_upgrade()` as a test scripts it: it asks the skin for credentials first (a missing answer stops it, not
/// connected), feeds the skin the errors set, runs `on_upgrade`, then answers `outcome`. Each call is recorded.
pub struct FakeUpgrader {
    pub outcome: RefCell<UpgradeOutcome>,
    pub skin_errors: RefCell<Vec<UpgraderError>>,
    pub on_upgrade: RefCell<Option<Box<dyn Fn()>>>,
    pub calls: RefCell<Vec<String>>,
    pub asks_credentials: Cell<bool>,
    /// What `install()` answers (installed, nothing else, when unset); `on_upgrade` runs before it answers.
    pub installed: RefCell<Option<InstallOutcome>>,
}

impl Default for FakeUpgrader {
    fn default() -> FakeUpgrader {
        FakeUpgrader {
            outcome: RefCell::new(UpgradeOutcome {
                items: std::collections::BTreeMap::new(),
                skin_result: None,
                connected: true,
            }),
            skin_errors: RefCell::new(Vec::new()),
            on_upgrade: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
            asks_credentials: Cell::new(true),
            installed: RefCell::new(None),
        }
    }
}

impl FakeUpgrader {
    fn bulk_upgrade(
        &self,
        what: &str,
        items: &[String],
        skin: &dyn UpgraderSkin,
    ) -> UpgradeOutcome {
        self.calls
            .borrow_mut()
            .push(format!("{what} {}", items.join(",")));
        if self.asks_credentials.get() && skin.request_credentials(None, "", false).is_none() {
            return UpgradeOutcome {
                items: std::collections::BTreeMap::new(),
                skin_result: None,
                connected: false,
            };
        }
        for error in self.skin_errors.borrow().iter() {
            skin.error(error);
        }
        if let Some(on_upgrade) = self.on_upgrade.borrow().as_ref() {
            on_upgrade();
        }
        self.outcome.borrow().clone()
    }
}

impl Upgrader for FakeUpgrader {
    fn upgrade_plugins(&self, files: &[String], skin: &dyn UpgraderSkin) -> UpgradeOutcome {
        self.bulk_upgrade("upgrade_plugins", files, skin)
    }
    fn upgrade_themes(&self, stylesheets: &[String], skin: &dyn UpgraderSkin) -> UpgradeOutcome {
        self.bulk_upgrade("upgrade_themes", stylesheets, skin)
    }
    fn install_plugin(
        &self,
        source: &PackageSource,
        overwrite: &str,
        skin: &dyn UpgraderSkin,
    ) -> InstallOutcome {
        self.calls
            .borrow_mut()
            .push(format!("install_plugin {source:?} {overwrite:?}"));
        let not_installed = InstallOutcome {
            installed: false,
            skin_result: None,
            source_selection_error: None,
            item: None,
            destination_name: None,
            new_data: None,
        };
        if self.asks_credentials.get() && skin.request_credentials(None, "", false).is_none() {
            return not_installed;
        }
        for error in self.skin_errors.borrow().iter() {
            skin.error(error);
        }
        if let Some(on_upgrade) = self.on_upgrade.borrow().as_ref() {
            on_upgrade();
        }
        self.installed.borrow().clone().unwrap_or(InstallOutcome {
            installed: true,
            ..not_installed
        })
    }
    fn install_theme(
        &self,
        source: &PackageSource,
        overwrite: &str,
        skin: &dyn UpgraderSkin,
    ) -> InstallOutcome {
        self.calls.borrow_mut().push(format!(
            "install_theme {source:?} {overwrite:?} api {}",
            skin.api().is_some()
        ));
        let not_installed = InstallOutcome {
            installed: false,
            skin_result: None,
            source_selection_error: None,
            item: None,
            destination_name: None,
            new_data: None,
        };
        if self.asks_credentials.get() && skin.request_credentials(None, "", false).is_none() {
            return not_installed;
        }
        for error in self.skin_errors.borrow().iter() {
            skin.error(error);
        }
        if let Some(on_upgrade) = self.on_upgrade.borrow().as_ref() {
            on_upgrade();
        }
        self.installed.borrow().clone().unwrap_or(InstallOutcome {
            installed: true,
            ..not_installed
        })
    }
    fn strings_up_to_date(&self, kind: ExtensionKind) -> String {
        match kind {
            ExtensionKind::Plugin => "The plugin is at the latest version.".into(),
            ExtensionKind::Theme => "The theme is at the latest version.".into(),
        }
    }
}

/// The private `upgrader` attachments: `store()` keeps the file as package 100, 101, … owned by its owner, private,
/// in the `upgrader` context (or answers `store_error`); `delete()` removes it (or answers `false` with
/// `delete_fails`). Each call is recorded.
#[derive(Default)]
pub struct FakePackages {
    pub packages: RefCell<Vec<StoredPackage>>,
    pub calls: RefCell<Vec<String>>,
    pub store_error: RefCell<Option<PackageError>>,
    pub delete_fails: Cell<bool>,
}

impl FakePackages {
    /// A package already stored, as a test sets it.
    pub fn keep(&self, id: u64, owner: u64, private: bool, upgrader_context: bool) {
        self.packages.borrow_mut().push(StoredPackage {
            id,
            path: format!("/uploads/package-{id}.zip").into(),
            filename: format!("package-{id}.zip"),
            owner,
            private,
            upgrader_context,
        });
    }
}

impl UploadedPackages for FakePackages {
    fn store(&self, file: &UploadedFile, owner: u64) -> Result<StoredPackage, PackageError> {
        self.calls
            .borrow_mut()
            .push(format!("store {} {owner}", file.name));
        if let Some(error) = self.store_error.borrow().clone() {
            return Err(error);
        }
        let id = 100 + self.packages.borrow().len() as u64;
        let package = StoredPackage {
            id,
            path: format!("/uploads/{}", file.name).into(),
            filename: file.name.clone(),
            owner,
            private: true,
            upgrader_context: true,
        };
        self.packages.borrow_mut().push(package.clone());
        Ok(package)
    }
    fn find(&self, id: u64) -> Option<StoredPackage> {
        self.calls.borrow_mut().push(format!("find {id}"));
        self.packages.borrow().iter().find(|p| p.id == id).cloned()
    }
    fn delete(&self, id: u64) -> bool {
        self.calls.borrow_mut().push(format!("delete {id}"));
        if self.delete_fails.get() {
            return false;
        }
        self.packages.borrow_mut().retain(|p| p.id != id);
        true
    }
}

// ---- User meta and the directory -------------------------------------------------------------------------------

/// One recorded `(meta type, object, key, value)` update.
pub type MetaUpdate = (String, u64, Vec<u8>, PhpValue);

/// `update_metadata()`: each update recorded as `(meta type, object, key, value)`; it answers `outcome` (a new row,
/// meta ID 42, when unset).
#[derive(Default)]
pub struct FakeMeta {
    pub updates: RefCell<Vec<MetaUpdate>>,
    pub outcome: RefCell<Option<Result<UpdateOutcome, MetadataError>>>,
    /// What `get_metadata( …, $single = true )` answers, by `(object, key)` (an empty string when unset).
    pub stored: RefCell<HashMap<(u64, Vec<u8>), PhpValue>>,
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
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        self.updates.borrow_mut().push((
            meta_type.name().to_owned(),
            object.0,
            key.as_bytes().to_vec(),
            value,
        ));
        self.outcome
            .borrow_mut()
            .take()
            .unwrap_or(Ok(UpdateOutcome::Added(MetaId(42))))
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
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        assert!(single, "only single reads are faked");
        let key = key.expect("a key").as_bytes().to_vec();
        Ok(self
            .stored
            .borrow()
            .get(&(object.0, key))
            .cloned()
            .unwrap_or_else(|| PhpValue::Str(Vec::new())))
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

/// `plugins_api( 'plugin_information' )`: the answer a test set for a slug (`plugins_api_failed` for any other);
/// each call recorded as `(slug, fields)`.
#[derive(Default)]
pub struct FakeDirectory {
    pub plugins: RefCell<HashMap<String, Result<PhpValue, DirectoryError>>>,
    pub calls: RefCell<Vec<(String, PhpValue)>>,
    /// What `themes_api( 'theme_information' )` answers, by slug (`themes_api_failed` when unset).
    pub themes: RefCell<HashMap<String, Result<PhpValue, DirectoryError>>>,
    /// What `themes_api( 'query_themes' )` answers (an empty object when unset).
    pub query: RefCell<Option<Result<PhpValue, DirectoryError>>>,
    /// Each `query_themes()` call's arguments.
    pub queries: RefCell<Vec<PhpValue>>,
}

impl ExtensionDirectory for FakeDirectory {
    fn plugin_information(
        &self,
        slug: &str,
        fields: &PhpValue,
    ) -> Result<PhpValue, DirectoryError> {
        self.calls
            .borrow_mut()
            .push((slug.to_owned(), fields.clone()));
        self.plugins.borrow().get(slug).cloned().unwrap_or_else(|| {
            Err(DirectoryError {
                code: "plugins_api_failed".into(),
                message: "Plugin not found.".into(),
                data: PhpValue::Null,
            })
        })
    }
    fn query_themes(&self, args: &PhpValue) -> Result<PhpValue, DirectoryError> {
        self.queries.borrow_mut().push(args.clone());
        self.query
            .borrow()
            .clone()
            .unwrap_or_else(|| Ok(php_object(Vec::new())))
    }
    fn theme_information(&self, slug: &str, fields: &PhpValue) -> Result<PhpValue, DirectoryError> {
        self.calls
            .borrow_mut()
            .push((slug.to_owned(), fields.clone()));
        self.themes.borrow().get(slug).cloned().unwrap_or_else(|| {
            Err(DirectoryError {
                code: "themes_api_failed".into(),
                message: "Theme not found.".into(),
                data: PhpValue::Null,
            })
        })
    }
}

/// A PHP object (`stdClass`) with these properties.
pub fn php_object(properties: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".into(),
        properties: properties
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    }
}

/// A PHP array with string keys.
pub fn php_array(entries: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(
        entries
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    )
}

/// A PHP string.
pub fn php_str(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

// ---- The file editor -------------------------------------------------------------------------------------------

/// `session_cookie()`: the cookie set, counting each mint.
#[derive(Default)]
pub struct FakeLoopback {
    pub cookie: RefCell<Option<(String, String)>>,
    pub minted: Cell<u32>,
}

impl LoopbackCookies for FakeLoopback {
    fn mint(&self) -> Option<LoopbackAuth> {
        self.minted.set(self.minted.get() + 1);
        self.cookie
            .borrow()
            .as_ref()
            .map(|(name, value)| LoopbackAuth {
                cookie_name: name.clone(),
                cookie_value: Secret::new(value.clone()),
            })
    }
}

/// One recorded edit, with the loopback cookie's `(name, value)` it was given.
pub type RecordedEdit = (FileEdit, Option<(String, String)>);

/// `wp_edit_theme_plugin_file()`: each edit recorded with the loopback cookie's `(name, value)`; it answers `fails`
/// (`Ok` when unset), and `missing_theme_or_plugin` for an empty theme or plugin, as WordPress does.
#[derive(Default)]
pub struct FakeFileEditor {
    pub edits: RefCell<Vec<RecordedEdit>>,
    pub fails: RefCell<Option<EditError>>,
}

impl FileEditor for FakeFileEditor {
    fn edit(&self, edit: &FileEdit, loopback: Option<&LoopbackAuth>) -> Result<(), EditError> {
        self.edits.borrow_mut().push((
            edit.clone(),
            loopback.map(|l| (l.cookie_name.clone(), l.cookie_value.as_str().to_owned())),
        ));
        let owner = match &edit.target {
            speedyspec_wp_filesystem_contracts::EditTarget::Theme(o)
            | speedyspec_wp_filesystem_contracts::EditTarget::Plugin(o) => o,
        };
        if owner.is_empty() {
            return Err(EditError {
                code: "missing_theme_or_plugin".into(),
                message: String::new(),
                data: PhpValue::Null,
            });
        }
        match self.fails.borrow().clone() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

// ---- The world --------------------------------------------------------------------------------------------------

/// Every area unbound; the always-bound ports are the fakes above.
pub struct World {
    pub identity: Rc<FakeIdentity>,
    pub meta: Rc<FakeMeta>,
    pub options: Rc<FakeOptions>,
    pub hooks: Rc<FakeHooks>,
    pub builders: Rc<FakeAnswerBuilders>,
    pub helpers: Rc<FakeHelpers>,
    pub writes: Rc<FakeWriteRunner>,
    pub guard: Rc<FakeGuard>,
    pub files: Rc<FakeFiles>,
    pub loopback: Rc<FakeLoopback>,
    pub bulk: Rc<FakeBulk>,
    /// The classic screen; `None` is [`UnusedClassic`].
    pub classic: Option<Rc<FakeClassic>>,
    pub multisite: bool,
}

impl World {
    pub fn new() -> World {
        let hooks = Rc::new(FakeHooks::default());
        World {
            identity: Rc::new(FakeIdentity::default()),
            meta: Rc::new(FakeMeta::default()),
            options: Rc::new(FakeOptions::default()),
            bulk: Rc::new(FakeBulk {
                hooks: hooks.clone(),
                ..FakeBulk::default()
            }),
            hooks,
            builders: Rc::new(FakeAnswerBuilders::default()),
            helpers: Rc::new(FakeHelpers::default()),
            writes: Rc::new(FakeWriteRunner::default()),
            guard: Rc::new(FakeGuard::default()),
            files: Rc::new(FakeFiles::default()),
            loopback: Rc::new(FakeLoopback::default()),
            classic: None,
            multisite: false,
        }
    }

    pub fn ports(&self) -> ExtensionPorts {
        ExtensionPorts {
            identity: self.identity.clone(),
            options: self.options.clone(),
            network_options: self.options.clone(),
            meta: self.meta.clone(),
            hooks: self.hooks.clone(),
            builders: self.builders.clone(),
            helpers: self.helpers.clone(),
            writes: self.writes.clone(),
            guard: self.guard.clone(),
            files: self.files.clone(),
            loopback: self.loopback.clone(),
            bulk: self.bulk.clone(),
            classic: match &self.classic {
                Some(classic) => classic.clone(),
                None => Rc::new(UnusedClassic),
            },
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
