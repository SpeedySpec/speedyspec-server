//! A world of fakes for the privacy routes: a fake for every port of `PrivacyPorts`, counting what was called, and a
//! way to call a route by name as the REST transport would. A port the tests leave unbound is `None` in the world.
//! Fakes for ports no test calls yet answer `unimplemented!()`.
#![allow(dead_code)]

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use speedyspec_admin::text::TextHelpers;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminReply, AdminRoute, CapturedAsset, PrivacyStep,
    RouteHandler, RouteName, RouteRegistry, ScreenEntry, StepEnd, WriteScope, unavailable_reply,
};
use speedyspec_admin_privacy::{
    PhpAnswer, PrivacyHelpers, PrivacyPorts, PrivacyRequestList, RegisteredCallback, Registration,
    privacy_operations, privacy_registrar,
};
use speedyspec_admin_shell::{
    DataExitAnswer, RestoreGlobals, ScreenExitAnswer, SettingsError, ShellFailure, ShellHelpers,
    ShellHooks,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{
    Filter, MimeFilter, MimeType, Post, PostArg, PostError, PostId, PostObject, PostRef,
    PostReturn, PostStatusName, PostTypeArg, PostTypeName, PostWrites, Posts, Slug, WriteResult,
};
use speedyspec_wp_privacy_contracts::{
    PersonalDataPages, PortError, PrivacyError, RequestId, RequestType, StepEnded, UserRequest,
    UserRequests,
};
use speedyspec_wp_scripts_contracts::DependencyKind;
use speedyspec_wp_users_contracts::{Redacted, User, UserError, UserField, UserId, Users};

pub const SITE: &str = "https://site.test";
pub const ADMIN: &str = "https://site.test/wp-admin/";

pub const EXPORT: &str = "export_personal_data";
pub const ERASE: &str = "remove_personal_data";

// ---- Capabilities -----------------------------------------------------------------------------------------------

/// `current_user_can()`: the capabilities granted to every signed-in caller; every check is kept.
#[derive(Default)]
pub struct FakeIdentity {
    pub granted: RefCell<BTreeSet<String>>,
    pub asked: RefCell<Vec<String>>,
}

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        self.asked.borrow_mut().push(capability.to_owned());
        user.is_some() && self.granted.borrow().contains(capability)
    }
}

// ---- Helpers ----------------------------------------------------------------------------------------------------

/// The WordPress helpers: words untranslated (a `translated` map may give a word another), `sanitize_text_field()`
/// trimming. `wp_kses()` with the inline subset drops `<script>` tags and keeps the rest.
#[derive(Default)]
pub struct FakeHelpers {
    pub failure: RefCell<Option<ShellFailure>>,
    /// A failure the `sanitize_text_field` filter meets (kept, and `''` answered).
    pub text_field_fails: RefCell<Option<ShellFailure>>,
    pub sanitized: RefCell<Vec<String>>,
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
        html.replace("<script>", "").replace("</script>", "")
    }
    fn strip_all_tags(&self, s: &str) -> String {
        strip_tags(s)
    }
    fn entity_decode(&self, s: &str) -> String {
        s.replace("&amp;", "&")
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
        strip_tags(s)
    }
    fn home_url(&self, path: &str) -> String {
        format!("{SITE}/{path}")
    }
    fn is_rtl(&self) -> bool {
        false
    }
    fn timezone_string(&self) -> String {
        unimplemented!()
    }
    fn add_query_arg(&self, _: &str, _: &str, _: &str) -> String {
        unimplemented!()
    }
    fn remove_query_args(&self, _: &[&str], _: &str) -> String {
        unimplemented!()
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
        format!("{SITE}/wp-json/")
    }
    fn defer_admin_init(&self) -> bool {
        unimplemented!()
    }
    fn options_head(&self) -> String {
        unimplemented!()
    }
    fn sanitize_text_field(&self, text: &str) -> String {
        self.sanitized.borrow_mut().push(text.to_owned());
        if let Some(failure) = self.text_field_fails.borrow_mut().take() {
            self.fail(failure);
            return String::new();
        }
        text.trim().to_owned()
    }
    fn set_transient(&self, _: &str, _: HookValue, _: i64) -> bool {
        unimplemented!()
    }
    fn wp_get_allowed_options(&self) -> Vec<(String, Vec<String>)> {
        unimplemented!()
    }
    fn add_settings_error(&self, _: &str, _: &str, _: &str, _: &str) {
        unimplemented!()
    }
    fn get_settings_errors(&self) -> Vec<SettingsError> {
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
    text.trim().to_owned()
}

/// One registration of a fake registration filter: what the step sees of it, and what its callback answers.
#[derive(Clone)]
pub struct FakeRegistered {
    pub registration: Registration,
    pub answer: PhpAnswer,
}

impl FakeRegistered {
    /// An entry `key` named `name`, its callback callable and answering `answer`.
    pub fn callable(key: &str, name: &str, answer: Value) -> Self {
        FakeRegistered {
            registration: Registration::Entry {
                key: Value::from(key),
                friendly_name: Some(name.to_owned()),
                callback: RegisteredCallback::Callable,
            },
            answer: PhpAnswer::Value(answer),
        }
    }
}

/// The privacy routes' own helpers: `is_email()` is any text with an `@`; `_n()` picks the singular for 1. The
/// registration filters answer `exporters` and `erasers` (`None`: no array); every callback call and step filter is
/// kept; the step filters answer `filter_answer`, else the response they were given.
pub struct FakePrivacyHelpers {
    pub plurals: RefCell<Vec<(String, u64)>>,
    pub exporters: RefCell<Option<Vec<FakeRegistered>>>,
    pub erasers: RefCell<Option<Vec<FakeRegistered>>>,
    /// The registration filters fired, with the friendly name's key.
    pub registered: RefCell<Vec<(String, String)>>,
    /// The callbacks called: `(index, email, page)`.
    pub calls: RefCell<Vec<(usize, String, i64)>>,
    /// The step filters fired, with their arguments.
    pub filtered: RefCell<Vec<(String, Vec<Value>)>>,
    pub filter_answer: RefCell<Option<PhpAnswer>>,
    /// A failure the next callback meets.
    pub callback_fails: RefCell<Option<ShellFailure>>,
}

impl Default for FakePrivacyHelpers {
    fn default() -> Self {
        FakePrivacyHelpers {
            plurals: RefCell::default(),
            exporters: RefCell::new(Some(Vec::new())),
            erasers: RefCell::new(Some(Vec::new())),
            registered: RefCell::default(),
            calls: RefCell::default(),
            filtered: RefCell::default(),
            filter_answer: RefCell::default(),
            callback_fails: RefCell::default(),
        }
    }
}

impl FakePrivacyHelpers {
    fn list(&self, hook: &str) -> &RefCell<Option<Vec<FakeRegistered>>> {
        if hook == "wp_privacy_personal_data_exporters" {
            &self.exporters
        } else {
            &self.erasers
        }
    }
}

impl PrivacyHelpers for FakePrivacyHelpers {
    fn is_email(&self, text: &str) -> bool {
        text.contains('@')
    }
    fn translate_plural(&self, single: &str, plural: &str, number: u64) -> String {
        self.plurals.borrow_mut().push((single.to_owned(), number));
        if number == 1 { single } else { plural }.to_owned()
    }
    fn esc_html(&self, text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    }
    fn registrations(
        &self,
        hook: &str,
        name_key: &str,
    ) -> Result<Option<Vec<Registration>>, ShellFailure> {
        self.registered
            .borrow_mut()
            .push((hook.to_owned(), name_key.to_owned()));
        Ok(self
            .list(hook)
            .borrow()
            .as_ref()
            .map(|list| list.iter().map(|r| r.registration.clone()).collect()))
    }
    fn call_registered(
        &self,
        index: usize,
        email: &str,
        page: i64,
    ) -> Result<PhpAnswer, ShellFailure> {
        self.calls
            .borrow_mut()
            .push((index, email.to_owned(), page));
        if let Some(failure) = self.callback_fails.borrow_mut().take() {
            return Err(failure);
        }
        // The last registration filter fired decides which list the index is of.
        let hook = self.registered.borrow().last().map(|(h, _)| h.clone());
        let list = self.list(hook.as_deref().unwrap_or_default()).borrow();
        Ok(list.as_ref().expect("a list was registered")[index]
            .answer
            .clone())
    }
    fn filter_step(&self, hook: &str, args: &[Value]) -> Result<PhpAnswer, ShellFailure> {
        self.filtered
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        Ok(self
            .filter_answer
            .borrow()
            .clone()
            .unwrap_or_else(|| PhpAnswer::Value(args[0].clone())))
    }
}

// ---- Hooks ------------------------------------------------------------------------------------------------------

/// WordPress's hooks: no route here fires one; every call is kept.
#[derive(Default)]
pub struct FakeHooks {
    pub fired: RefCell<Vec<String>>,
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.fired.borrow_mut().push(hook.to_owned());
        Ok(args.first().cloned().unwrap_or(Value::Null))
    }
    fn do_action(&self, hook: &str, _: &[Value]) -> Result<(), ShellFailure> {
        self.fired.borrow_mut().push(hook.to_owned());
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

// ---- The write-side ports ---------------------------------------------------------------------------------------

/// `_wp_admin_rest_write()`: runs the write, counting it and its prefix. Like the PHP scope, it answers a helper
/// failure met during the write (still pending in `watch`'s helpers) as `{prefix}_write_died` or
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
}

/// The exporter and eraser step bracket: runs the step and answers how it ended, as the PHP bracket does when the
/// step neither printed nor died. `ending` stands for what the PHP bracket finds after a die (a sent JSON answer, a
/// `wp_die()`); `rethrow` for a PHP exception the step did not throw itself.
#[derive(Default)]
pub struct FakeStep {
    pub runs: Cell<usize>,
    pub ending: RefCell<Option<StepEnd>>,
    pub rethrow: Cell<bool>,
}

impl PrivacyStep for FakeStep {
    fn run(&self, step: &mut dyn FnMut() -> Result<Value, StepEnd>) -> Result<StepEnd, AdminError> {
        self.runs.set(self.runs.get() + 1);
        let answer = step();
        if self.rethrow.get() {
            return Err(AdminError::Handler {
                code: "internal_server_error".into(),
                message: "There has been a critical error on this website.".into(),
                status: 500,
            });
        }
        if let Some(ending) = self.ending.borrow().clone() {
            return Ok(ending);
        }
        Ok(match answer {
            Ok(value) => StepEnd::Answered(value),
            Err(end) => end,
        })
    }
}

// ---- Posts ------------------------------------------------------------------------------------------------------

/// `wp_posts` in memory: every `get_post()` and `wp_delete_post()` is kept; `refuse_delete` makes
/// `wp_delete_post()` answer `false` for those ids; `fail` makes every read fail as a database would.
#[derive(Default)]
pub struct FakePosts {
    pub posts: RefCell<BTreeMap<u64, Post>>,
    pub reads: RefCell<Vec<u64>>,
    pub deletes: RefCell<Vec<(i64, bool)>>,
    pub refuse_delete: RefCell<BTreeSet<i64>>,
    pub fail: Cell<bool>,
}

impl FakePosts {
    /// A post `id` of `post_type`, its `post_name` `name`.
    pub fn add(&self, id: u64, post_type: &str, name: &str) {
        let post = Post {
            id: PostId(id),
            post_type: PostTypeName::new(post_type),
            name: Slug::from(name),
            ..Post::default()
        };
        self.posts.borrow_mut().insert(id, post);
    }
}

impl Posts for FakePosts {
    fn get(&self, id: PostRef, _: Filter) -> Result<Option<Post>, PostError> {
        let PostRef::Id(PostId(id)) = id else {
            panic!("the privacy routes read posts by id")
        };
        self.reads.borrow_mut().push(id);
        if self.fail.get() {
            return Err(PostError::Db("the database went away".into()));
        }
        Ok(self.posts.borrow().get(&id).cloned())
    }
    fn field(&self, _: &str, _: PostRef, _: Filter) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn status(&self, _: PostRef) -> Result<Option<PostStatusName>, PostError> {
        unimplemented!()
    }
    fn post_type(&self, _: PostRef) -> Result<Option<PostTypeName>, PostError> {
        unimplemented!()
    }
    fn mime_type(&self, _: PostRef) -> Result<Option<MimeType>, PostError> {
        unimplemented!()
    }
    fn ancestors(&self, _: PostRef) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn parent_id(&self, _: PostRef) -> Result<Option<PostId>, PostError> {
        unimplemented!()
    }
    fn page_by_path(&self, _: &str, _: &PostTypeArg) -> Result<Option<Post>, PostError> {
        unimplemented!()
    }
    fn page_uri(&self, _: PostRef) -> Result<Option<Vec<u8>>, PostError> {
        unimplemented!()
    }
    fn all_page_ids(&self) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn count_posts(&self, _: &PostTypeName, _: &str) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn count_attachments(&self, _: Option<&MimeFilter>) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_date(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_modified(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn available_mime_types(&self, _: &PostTypeName) -> Result<Vec<MimeType>, PostError> {
        unimplemented!()
    }
    fn update_cache(&self, _: &[Post]) -> Result<(), PostError> {
        unimplemented!()
    }
    fn clean_cache(&self, _: PostId) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_caches(&self, _: &[PostId], _: bool, _: bool) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_parent_caches(&self, _: &[PostId]) -> Result<(), PostError> {
        unimplemented!()
    }
}

impl PostWrites for FakePosts {
    fn insert(&self, _: PhpValue, _: bool, _: bool) -> Result<WriteResult, PostError> {
        unimplemented!()
    }
    fn update(&self, _: PhpValue, _: bool, _: bool) -> Result<WriteResult, PostError> {
        unimplemented!()
    }
    fn delete(&self, post_id: i64, force: bool) -> Result<PostReturn, PostError> {
        self.deletes.borrow_mut().push((post_id, force));
        if self.refuse_delete.borrow().contains(&post_id) {
            return Ok(PostReturn::Value(PhpValue::Bool(false)));
        }
        let removed = self.posts.borrow_mut().remove(&(post_id as u64));
        Ok(match removed {
            Some(post) => PostReturn::Post(Box::new(PostObject::new(post))),
            None => PostReturn::Value(PhpValue::Null),
        })
    }
    fn trash(&self, _: PostArg) -> Result<PostReturn, PostError> {
        unimplemented!()
    }
    fn untrash(&self, _: PostArg) -> Result<PostReturn, PostError> {
        unimplemented!()
    }
    fn publish(&self, _: PostArg) -> Result<(), PostError> {
        unimplemented!()
    }
    fn check_and_publish_future(&self, _: PostArg) -> Result<(), PostError> {
        unimplemented!()
    }
    fn transition(
        &self,
        _: &PostStatusName,
        _: &PostStatusName,
        _: &PostObject,
    ) -> Result<PostObject, PostError> {
        unimplemented!()
    }
    fn stick(&self, _: i64) -> Result<(), PostError> {
        unimplemented!()
    }
    fn unstick(&self, _: i64) -> Result<(), PostError> {
        unimplemented!()
    }
    fn add_ping(&self, _: PostArg, _: &PhpValue) -> Result<Option<u64>, PostError> {
        unimplemented!()
    }
    fn set_post_type(&self, _: i64, _: &PhpValue) -> Result<Option<u64>, PostError> {
        unimplemented!()
    }
    fn delete_auto_drafts(&self) -> Result<(), PostError> {
        unimplemented!()
    }
}

// ---- Users ------------------------------------------------------------------------------------------------------

/// Users by login; every lookup is kept.
#[derive(Default)]
pub struct FakeUsers {
    pub by_login: RefCell<HashMap<String, String>>,
    pub lookups: RefCell<Vec<(UserField, String)>>,
}

impl FakeUsers {
    /// A user `login` whose email is `email`.
    pub fn add(&self, login: &str, email: &str) {
        self.by_login
            .borrow_mut()
            .insert(login.to_owned(), email.to_owned());
    }
}

impl Users for FakeUsers {
    fn data_by(&self, _: &PhpValue, _: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        unimplemented!()
    }
    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        let login = String::from_utf8_lossy(value).into_owned();
        self.lookups.borrow_mut().push((field, login.clone()));
        assert_eq!(
            field,
            UserField::Login,
            "the requester is looked up by login"
        );
        Ok(self.by_login.borrow().get(&login).map(|email| User {
            id: UserId(2),
            login: login.as_bytes().to_vec(),
            pass: Redacted::new("$wp$hash"),
            nicename: login.as_bytes().to_vec(),
            email: email.as_bytes().to_vec(),
            url: Vec::new(),
            registered: b"2024-01-01 00:00:00".to_vec(),
            activation_key: Redacted::default(),
            status: 0,
            display_name: login.as_bytes().to_vec(),
            spam: None,
            deleted: None,
            extra: Vec::new(),
        }))
    }
}

// ---- Privacy ----------------------------------------------------------------------------------------------------

/// Personal data requests: what was created, sent, resent and completed, in order. `create_refusal` makes
/// `wp_create_user_request()` answer that `WP_Error`; `create_falsy` a falsy id; `refused` the ids `resend` and
/// `complete` answer a `WP_Error` for; `fail` makes every call fail as the database would.
pub struct FakeRequests {
    pub types: RefCell<Vec<String>>,
    pub created: RefCell<Vec<(String, String, String)>>,
    pub sent: RefCell<Vec<u64>>,
    pub resent: RefCell<Vec<u64>>,
    pub completed: RefCell<Vec<u64>>,
    pub next_id: Cell<u64>,
    pub create_refusal: RefCell<Option<PrivacyError>>,
    pub create_falsy: Cell<bool>,
    pub refused: RefCell<BTreeSet<u64>>,
    pub fail: Cell<bool>,
    /// The requests `wp_get_user_request()` finds.
    pub stored: RefCell<BTreeMap<u64, UserRequest>>,
}

impl Default for FakeRequests {
    fn default() -> Self {
        FakeRequests {
            types: RefCell::new(vec![EXPORT.into(), ERASE.into()]),
            created: RefCell::default(),
            sent: RefCell::default(),
            resent: RefCell::default(),
            completed: RefCell::default(),
            next_id: Cell::new(100),
            create_refusal: RefCell::default(),
            create_falsy: Cell::new(false),
            refused: RefCell::default(),
            fail: Cell::new(false),
            stored: RefCell::default(),
        }
    }
}

impl FakeRequests {
    /// How many writes were made: created, sent, resent and completed.
    pub fn writes(&self) -> usize {
        self.created.borrow().len()
            + self.sent.borrow().len()
            + self.resent.borrow().len()
            + self.completed.borrow().len()
    }

    fn check(&self) -> Result<(), PortError> {
        if self.fail.get() {
            return Err(PortError("the database went away".into()));
        }
        Ok(())
    }

    fn outcome(&self, id: RequestId) -> Result<(), PrivacyError> {
        if self.refused.borrow().contains(&id.0) {
            Err(PrivacyError {
                code: "privacy_request_error".into(),
                message: format!("Request {} could not be sent.", id.0),
            })
        } else {
            Ok(())
        }
    }
}

impl UserRequests for FakeRequests {
    fn action_types(&self) -> Vec<String> {
        self.types.borrow().clone()
    }
    fn create(
        &self,
        email: &str,
        action: &str,
        status: &str,
    ) -> Result<Result<Option<RequestId>, PrivacyError>, PortError> {
        self.check()?;
        self.created
            .borrow_mut()
            .push((email.to_owned(), action.to_owned(), status.to_owned()));
        if let Some(refusal) = self.create_refusal.borrow().clone() {
            return Ok(Err(refusal));
        }
        if self.create_falsy.get() {
            return Ok(Ok(None));
        }
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        Ok(Ok(Some(RequestId(id))))
    }
    fn send(&self, id: RequestId) -> Result<Result<(), PrivacyError>, PortError> {
        self.check()?;
        self.sent.borrow_mut().push(id.0);
        Ok(Ok(()))
    }
    fn resend(&self, id: RequestId) -> Result<Result<(), PrivacyError>, PortError> {
        self.check()?;
        self.resent.borrow_mut().push(id.0);
        Ok(self.outcome(id))
    }
    fn complete(&self, id: RequestId) -> Result<Result<(), PrivacyError>, PortError> {
        self.check()?;
        self.completed.borrow_mut().push(id.0);
        Ok(self.outcome(id))
    }
    fn get(&self, id: RequestId) -> Result<Option<UserRequest>, PortError> {
        self.check()?;
        Ok(self.stored.borrow().get(&id.0).cloned())
    }
    fn cleanup(&self) -> Result<(), PortError> {
        unimplemented!()
    }
}

/// Core's exporter and eraser pages: the routes never call them (core's step filters, which admin-php attaches,
/// do); bound, they let the steps run.
#[derive(Default)]
pub struct FakePages;

impl PersonalDataPages for FakePages {
    fn export_page(
        &self,
        _: serde_json::Value,
        _: i64,
        _: &str,
        _: i64,
        _: RequestId,
        _: bool,
        _: &str,
    ) -> Result<Result<serde_json::Value, StepEnded>, PortError> {
        unimplemented!()
    }
    fn erasure_page(
        &self,
        _: serde_json::Value,
        _: i64,
        _: &str,
        _: i64,
        _: RequestId,
    ) -> Result<Result<serde_json::Value, StepEnded>, PortError> {
        unimplemented!()
    }
    fn default_exporters(&self) -> serde_json::Value {
        unimplemented!()
    }
    fn default_erasers(&self) -> serde_json::Value {
        unimplemented!()
    }
}

/// The list of the answer: `{ "type": …, "query": {…} }` for each read, kept.
#[derive(Default)]
pub struct FakeList {
    pub reads: RefCell<Vec<(RequestType, BTreeMap<String, String>)>>,
}

impl PrivacyRequestList for FakeList {
    fn list(&self, kind: RequestType, query: &BTreeMap<String, String>) -> Option<Value> {
        self.reads.borrow_mut().push((kind, query.clone()));
        Some(Value::map([
            ("type", Value::from(kind.as_str())),
            (
                "query",
                Value::map(
                    query
                        .iter()
                        .map(|(k, v)| (k.as_str(), Value::from(v.as_str()))),
                ),
            ),
        ]))
    }
}

// ---- The world --------------------------------------------------------------------------------------------------

/// Every port, faked. Nothing is granted; every area is bound except those the tests unbind.
pub struct World {
    pub identity: Rc<FakeIdentity>,
    pub helpers: Rc<FakeHelpers>,
    pub privacy_helpers: Rc<FakePrivacyHelpers>,
    pub hooks: Rc<FakeHooks>,
    pub scope: Rc<FakeWriteScope>,
    pub step: Rc<FakeStep>,
    pub pages_bound: Cell<bool>,
    pub posts: Rc<FakePosts>,
    pub posts_bound: Cell<bool>,
    pub post_writes_bound: Cell<bool>,
    pub users: Option<Rc<FakeUsers>>,
    pub requests: Option<Rc<FakeRequests>>,
    pub list: Option<Rc<FakeList>>,
}

impl World {
    pub fn new() -> World {
        let helpers: Rc<FakeHelpers> = Rc::default();
        let scope: Rc<FakeWriteScope> = Rc::default();
        *scope.watch.borrow_mut() = Some(helpers.clone());
        World {
            identity: Rc::default(),
            helpers,
            privacy_helpers: Rc::default(),
            hooks: Rc::default(),
            scope,
            step: Rc::default(),
            pages_bound: Cell::new(true),
            posts: Rc::default(),
            posts_bound: Cell::new(true),
            post_writes_bound: Cell::new(true),
            users: Some(Rc::default()),
            requests: Some(Rc::default()),
            list: Some(Rc::default()),
        }
    }

    /// Grants `capabilities` to every signed-in caller.
    pub fn grant(&self, capabilities: &[&str]) {
        self.identity
            .granted
            .borrow_mut()
            .extend(capabilities.iter().map(|c| (*c).to_owned()));
    }

    /// Grants what the export screen needs.
    pub fn export_screen(&self) {
        self.grant(&["export_others_personal_data"]);
    }

    /// Grants what the erase screen needs.
    pub fn erase_screen(&self) {
        self.grant(&["erase_others_personal_data", "delete_users"]);
    }

    /// A request `id` of `kind` (`export_personal_data` or `remove_personal_data`) for `email`: its post, and the
    /// request `wp_get_user_request()` finds.
    pub fn request(&self, id: u64, kind: &str, email: &str) {
        self.posts.add(id, "user_request", kind);
        self.requests().stored.borrow_mut().insert(
            id,
            UserRequest {
                id: RequestId(id),
                user_id: 0,
                email: email.to_owned(),
                action_name: kind.to_owned(),
                status: "request-confirmed".to_owned(),
                created: 0,
                modified: 0,
                confirmed: 0,
                completed: 0,
            },
        );
    }

    /// The requests port.
    pub fn requests(&self) -> Rc<FakeRequests> {
        self.requests.clone().expect("the privacy area is bound")
    }

    pub fn ports(&self) -> PrivacyPorts {
        PrivacyPorts {
            identity: self.identity.clone(),
            helpers: self.helpers.clone(),
            hooks: self.hooks.clone(),
            text: self.helpers.clone(),
            writes_scope: self.scope.clone(),
            step: self.step.clone(),
            posts: self
                .posts_bound
                .get()
                .then(|| self.posts.clone() as Rc<dyn Posts>),
            post_writes: self
                .post_writes_bound
                .get()
                .then(|| self.posts.clone() as Rc<dyn PostWrites>),
            users: self.users.clone().map(|p| p as Rc<dyn Users>),
            requests: self.requests.clone().map(|p| p as Rc<dyn UserRequests>),
            pages: (self.requests.is_some() && self.pages_bound.get())
                .then(|| Rc::new(FakePages) as Rc<dyn PersonalDataPages>),
            list: self.list.clone().map(|p| p as Rc<dyn PrivacyRequestList>),
            privacy_helpers: self.privacy_helpers.clone(),
        }
    }

    /// Every route the registrar registers.
    pub fn routes(self: &Rc<Self>) -> Vec<AdminRoute> {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        privacy_registrar(Rc::new(move || world.ports()))(&MemoryPageRegistry::new(), &routes);
        routes.routes()
    }

    /// Calls route `name` (always `POST`) as `user`, with a JSON-like `body` and the route's `path_params`, as the
    /// REST transport would. An error is answered as WordPress's REST server would send it.
    pub fn call(
        self: &Rc<Self>,
        name: &str,
        user: Option<u64>,
        path_params: &[(&str, Value)],
        body: &[(&str, Value)],
    ) -> AdminReply {
        let route = self
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .unwrap_or_else(|| panic!("no route {name}"));
        assert_eq!(route.methods, vec![RestMethod::Post], "{name}'s method");
        let handler = match &route.handler {
            RouteHandler::Plain(handler) => handler.clone(),
            RouteHandler::Operation(operation) => {
                let world = self.clone();
                privacy_operations(Rc::new(move || world.ports()))
                    .into_iter()
                    .find(|o| o.spec.name.as_str() == operation.as_str())
                    .unwrap_or_else(|| panic!("no operation {operation}"))
                    .handler
            }
        };
        let call = AdminCall {
            route: RouteName::new(name).unwrap(),
            method: RestMethod::Post,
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

/// A 200 answer's notices: each `(type, code, markup)`.
pub fn notices(reply: &AdminReply) -> Vec<(String, String, String)> {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    let Some(Value::List(notices)) = reply.body.get("notices") else {
        panic!("no notices in {:?}", reply.body)
    };
    notices
        .iter()
        .map(|n| {
            let text = |key: &str| match n.get(key) {
                Some(Value::String(s)) => s.clone(),
                other => panic!("{key}: {other:?}"),
            };
            (text("type"), text("code"), text("markup"))
        })
        .collect()
}

pub fn s(text: &str) -> Value {
    Value::from(text)
}

/// The routes' names.
pub const ADD: &str = "ss-admin-api/privacy-requests-create";
pub const BULK: &str = "ss-admin-api/privacy-requests-bulk";
pub const RETRY: &str = "ss-admin-api/privacy-requests-retry";
pub const EXPORT_STEP: &str = "ss-admin-api/privacy-export";
pub const ERASE_STEP: &str = "ss-admin-api/privacy-erase";

/// A signed-in caller.
pub const ME: Option<u64> = Some(1);
