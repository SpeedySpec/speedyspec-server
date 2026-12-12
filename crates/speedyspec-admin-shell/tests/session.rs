//! The session routes over fakes for every port: who is signed in (`GET`), signing in (`POST`, password and
//! application password, with the reference's origin rule, JWT tokens and cookies only for same-site requests),
//! signing out (`DELETE`), the components a user can open, and the administration email verification.

#[macro_use]
#[path = "support/stubs.rs"]
mod stubs;
#[path = "support/i18n.rs"]
mod i18n_support;
#[path = "support/meta.rs"]
mod meta_support;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminPage, AdminPath, AdminReply, AdminRoute, ClassicAdmin,
    ClassicEnvironment, ComponentId, ContractId, FormPost, PageCapabilityFilter, PageData,
    PageRegistry, RouteHandler, RouteName, RouteRegistry, ScreenEntry, ScreenScope,
};
use speedyspec_admin_shell::{
    DatabaseHealth, ResponseCookies, SESSION_ADMIN_EMAIL, SESSION_CREATE, ShellFailure,
    ShellHelpers, ShellHooks, ShellPorts, page_components, shell_operations, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_sites_contracts::{MySites, UserSite};
use speedyspec_wp_users_contracts::{
    AuthFailure, Authentication, Capabilities, Credentials, Nonces, Redacted, SessionClaims,
    SessionMethod, SessionTokens, SignedIn, Sites, TokenIssueError, TokenRejected, User, UserError,
    UserField, UserId, UserProfiles, Users, WpSession,
};

const SITE: &str = "https://site.test";
const ADMIN: &str = "https://site.test/wp-admin/";
const ADMIN_ORIGIN: &str = "https://admin.elsewhere.test";
const LOGGED_IN: &str = "wordpress_logged_in_hash";
const NOW: i64 = 1_800_000_000;
const EXPIRES: i64 = 1_800_172_800;

// ---- Fakes -------------------------------------------------------------------------------------------------------

/// Capabilities per site; the current site is shared with [`FakeSites`].
#[derive(Default)]
struct FakeIdentity {
    caps: RefCell<HashMap<(u64, u64), Vec<String>>>,
    site: Rc<Cell<u64>>,
    checked: RefCell<Vec<String>>,
}

impl FakeIdentity {
    fn grant(&self, user: u64, site: u64, caps: &[&str]) {
        self.caps
            .borrow_mut()
            .entry((user, site))
            .or_default()
            .extend(caps.iter().map(|c| (*c).to_owned()));
    }
}

impl Identity for FakeIdentity {
    fn can(&self, user: Option<u64>, capability: &str, _: &[Value]) -> bool {
        self.checked.borrow_mut().push(capability.to_owned());
        user.is_some_and(|u| {
            self.caps
                .borrow()
                .get(&(u, self.site.get()))
                .is_some_and(|caps| caps.iter().any(|c| c == capability))
        })
    }
}

#[derive(Default)]
struct FakeOptions {
    values: RefCell<HashMap<String, HookValue>>,
    writes: RefCell<Vec<(String, HookValue)>>,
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
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        self.writes
            .borrow_mut()
            .push((name.to_owned(), value.clone()));
        self.values.borrow_mut().insert(name.to_owned(), value);
        Ok(true)
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// A `wp_users` row whose display name is `User {id}`.
fn row(id: i64) -> User {
    User {
        id: UserId(id),
        login: format!("user{id}").into_bytes(),
        pass: Redacted::new(Vec::new()),
        nicename: format!("user{id}").into_bytes(),
        email: Vec::new(),
        url: Vec::new(),
        registered: Vec::new(),
        activation_key: Redacted::new(Vec::new()),
        status: 0,
        display_name: format!("User {id}").into_bytes(),
        spam: None,
        deleted: None,
        extra: Vec::new(),
    }
}

/// Every user exists; the shell looks one up by its id.
struct FakeUsers;

impl Users for FakeUsers {
    fn data_by(&self, _: &PhpValue, _: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        unimplemented!()
    }
    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        assert_eq!(field, UserField::Id);
        let id = std::str::from_utf8(value).unwrap().parse().unwrap();
        Ok(Some(row(id)))
    }
}

struct FakeProfiles;

impl UserProfiles for FakeProfiles {
    fn user_locale(&self, _: UserId) -> Result<String, UserError> {
        Ok("en_US".into())
    }
    fn avatar_url(&self, user: UserId) -> Result<String, UserError> {
        Ok(format!("https://avatar.test/{}", user.0))
    }
    fn user_setting(&self, _: UserId, _: &str) -> Result<Option<String>, UserError> {
        Ok(None)
    }
    fn set_user_setting(&self, _: UserId, _: &str, _: Option<&str>) -> Result<bool, UserError> {
        Ok(true)
    }
}

#[derive(Default)]
struct FakeCapabilities {
    super_admins: Vec<i64>,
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
        Ok(matches!(user, PhpValue::Int(u) if self.super_admins.contains(u)))
    }
}

/// Both sites ports: the users contracts' current blog and the admin's `MySites`.
struct FakeSites {
    site: Rc<Cell<u64>>,
    stack: RefCell<Vec<u64>>,
    blogs: Vec<UserSite>,
}

impl Sites for FakeSites {
    fn is_multisite(&self) -> Result<bool, UserError> {
        Ok(true)
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(self.site.get())
    }
    fn blog_prefix(&self, _: u64) -> Result<Vec<u8>, UserError> {
        unimplemented!()
    }
    fn blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<PhpValue, UserError> {
        unimplemented!()
    }
    fn update_blog_option(&self, _: u64, _: &[u8], _: &PhpValue) -> Result<bool, UserError> {
        unimplemented!()
    }
}

impl MySites for FakeSites {
    fn blogs_of_user(&self, _: UserId) -> Vec<UserSite> {
        self.blogs.clone()
    }
    fn site(&self, id: u64) -> Option<UserSite> {
        self.blogs.iter().find(|s| s.id == id).cloned()
    }
    fn home_url(&self, id: u64) -> String {
        format!("{SITE}/{id}/")
    }
    fn rest_url(&self, id: u64) -> String {
        format!("{SITE}/{id}/wp-json/")
    }
    fn switch_to(&self, id: u64) {
        self.stack.borrow_mut().push(self.site.get());
        self.site.set(id);
    }
    fn restore(&self) {
        let back = self.stack.borrow_mut().pop().expect("switched");
        self.site.set(back);
    }
}

/// Signs `ada`/`right` in as user 7; ends and logs out by recording. With `always_cookies`, it answers WordPress's
/// cookies whatever the credentials ask (as a native `Authentication` that ignored `cookies: false` would).
#[derive(Default)]
struct FakeAuth {
    always_cookies: Cell<bool>,
    signed: RefCell<Vec<Credentials>>,
    app_sessions: RefCell<Vec<(UserId, String)>>,
    ended: RefCell<Vec<(UserId, String)>>,
    logged_out: RefCell<Vec<UserId>>,
}

fn signed_in(user: i64, cookies: bool) -> SignedIn {
    SignedIn {
        user: UserId(user),
        session: WpSession {
            verifier: format!("verifier-{user}"),
            expiration: EXPIRES,
        },
        set_cookies: if cookies {
            vec![
                format!("wordpress_sec_hash=auth-{user}; path=/wp-admin; secure; HttpOnly"),
                format!("{LOGGED_IN}=logged-{user}; path=/; secure; HttpOnly"),
            ]
        } else {
            Vec::new()
        },
    }
}

impl Authentication for FakeAuth {
    fn sign_on(&self, credentials: &Credentials) -> Result<SignedIn, AuthFailure> {
        self.signed.borrow_mut().push(credentials.clone());
        if credentials.login == "ada" && credentials.password == "right" {
            Ok(signed_in(
                7,
                credentials.cookies || self.always_cookies.get(),
            ))
        } else {
            Err(AuthFailure {
                code: "incorrect_password".into(),
                message: "<strong>Error:</strong> The password you entered for the username <strong>ada</strong> is incorrect. <a href=\"https://site.test/wp-login.php?action=lostpassword\">Lost your password?</a>"
                    .into(),
            })
        }
    }
    fn application_password_session(
        &self,
        user: UserId,
        uuid: &str,
    ) -> Result<SignedIn, AuthFailure> {
        self.app_sessions.borrow_mut().push((user, uuid.to_owned()));
        Ok(signed_in(user.0, self.always_cookies.get()))
    }
    fn session_active(&self, _: UserId, _: &str) -> Result<bool, UserError> {
        Ok(true)
    }
    fn end_session(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.ended.borrow_mut().push((user, verifier.to_owned()));
        Ok(())
    }
    fn log_out(&self, user: UserId) -> Result<Vec<String>, UserError> {
        self.logged_out.borrow_mut().push(user);
        Ok(vec![
            "wordpress_sec_hash=+; expires=Thu, 01 Jan 1970 00:00:01 GMT; path=/wp-admin"
                .to_owned(),
            format!("{LOGGED_IN}=+; expires=Thu, 01 Jan 1970 00:00:01 GMT; path=/"),
        ])
    }
    fn validate_logged_in(&self, cookie_value: &str) -> Option<UserId> {
        (cookie_value == "logged-7").then_some(UserId(7))
    }
    fn logged_in_cookie_name(&self) -> String {
        LOGGED_IN.into()
    }
}

/// `jwt.<user>.<verifier>` tokens, refused once [`FakeAuth`] ended their session.
#[derive(Default)]
struct FakeTokens {
    fail: Cell<bool>,
    issued: RefCell<Vec<SessionMethod>>,
    auth: RefCell<Option<Rc<FakeAuth>>>,
}

impl SessionTokens for FakeTokens {
    fn issue(
        &self,
        signed_in: &SignedIn,
        method: SessionMethod,
    ) -> Result<String, TokenIssueError> {
        if self.fail.get() {
            return Err(TokenIssueError::Random("no entropy".into()));
        }
        self.issued.borrow_mut().push(method);
        Ok(format!(
            "jwt.{}.{}",
            signed_in.user.0, signed_in.session.verifier
        ))
    }
    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        let mut parts = token.splitn(3, '.');
        let (Some("jwt"), Some(user), Some(session)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(TokenRejected::Malformed);
        };
        let user = UserId(user.parse().map_err(|_| TokenRejected::Malformed)?);
        if let Some(auth) = self.auth.borrow().as_ref()
            && auth.ended.borrow().contains(&(user, session.to_owned()))
        {
            return Err(TokenRejected::SessionEnded);
        }
        Ok(SessionClaims {
            user,
            session: session.to_owned(),
            method: SessionMethod::Password,
            issued: NOW,
            expires: EXPIRES,
            id: "jti".into(),
        })
    }
}

struct FakeNonces;

impl Nonces for FakeNonces {
    fn create(&self, action: &str) -> String {
        format!("nonce-{action}")
    }
    fn verify(&self, _: &str, _: &str) -> Option<u8> {
        None
    }
}

struct Unused;

struct DatabaseUp;

impl DatabaseHealth for DatabaseUp {
    fn answers(&self) -> bool {
        true
    }
}

impl ClassicEnvironment for Unused {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

impl speedyspec_admin_contracts::MenuSource for Unused {
    fn entries(
        &self,
        _: Option<u64>,
    ) -> Result<Vec<speedyspec_admin_contracts::MenuEntry>, AdminError> {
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

#[derive(Default)]
struct FakeCookies(RefCell<Vec<String>>);

impl ResponseCookies for FakeCookies {
    fn set_cookie(&self, line: &str) {
        self.0.borrow_mut().push(line.to_owned());
    }
}

#[derive(Default)]
struct FakeHelpers {
    cookies: RefCell<HashMap<String, String>>,
    current_user: Cell<i64>,
    app_password: RefCell<Option<String>>,
    meta_caps: Vec<String>,
    failure: RefCell<Option<ShellFailure>>,
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        ADMIN.into()
    }
    fn validate_redirect(&self, url: &str) -> String {
        if url.starts_with(SITE) {
            url.to_owned()
        } else {
            String::new()
        }
    }
}

impl ShellHelpers for FakeHelpers {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, s: &str) -> String {
        let mut out = String::new();
        let mut inside = false;
        for c in s.chars() {
            match c {
                '<' => inside = true,
                '>' => inside = false,
                c if !inside => out.push(c),
                _ => {}
            }
        }
        out.trim().to_owned()
    }
    fn home_url(&self, path: &str) -> String {
        format!("{SITE}/{path}")
    }
    fn is_rtl(&self) -> bool {
        false
    }
    fn timezone_string(&self) -> String {
        "UTC".into()
    }
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> String {
        let sep = if url.contains('?') { '&' } else { '?' };
        format!("{url}{sep}{key}={value}")
    }
    fn remove_query_args(&self, _: &[&str], url: &str) -> String {
        url.to_owned()
    }
    fn kses_post(&self, html: &str) -> String {
        html.to_owned()
    }
    fn kses(&self, html: &str, _: &[(&str, &[&str])]) -> String {
        html.to_owned()
    }
    fn cookie_hash(&self) -> String {
        "hash".into()
    }
    fn cookie_path(&self) -> String {
        "/".into()
    }
    fn is_ssl(&self) -> bool {
        true
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        self.meta_caps.clone()
    }
    fn html_entity_decode(&self, s: &str) -> String {
        s.replace("&amp;", "&").replace("&#8217;", "\u{2019}")
    }
    fn admin_url_to(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
    }
    fn user_admin_url(&self) -> String {
        format!("{ADMIN}user/")
    }
    fn dashboard_url(&self, user: UserId) -> String {
        format!("{ADMIN}dashboard/{}", user.0)
    }
    fn has_active_blog(&self, _: UserId) -> bool {
        true
    }
    fn is_allowed_http_origin(&self, origin: &str) -> bool {
        origin == SITE || origin == ADMIN_ORIGIN
    }
    fn is_admin_origin(&self, origin: &str) -> bool {
        origin == ADMIN_ORIGIN
    }
    fn request_cookie(&self, name: &str) -> Option<String> {
        self.cookies.borrow().get(name).cloned()
    }
    fn set_current_user(&self, user: UserId) {
        self.current_user.set(user.0);
    }
    fn authenticated_app_password(&self) -> Option<String> {
        self.app_password.borrow().clone()
    }
    fn admin_email_verification(&self, redirect_to: &str) -> Value {
        Value::map([("redirectTo", Value::from(redirect_to))])
    }
    fn now(&self) -> i64 {
        NOW
    }
    fn maintenance_started(&self) -> Option<i64> {
        None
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
    fn page_screen(
        &self,
        _: &str,
        _: speedyspec_admin_contracts::AdminContext,
    ) -> speedyspec_admin_contracts::ScreenEntry {
        unimplemented!()
    }
    fn menu_refuses_screen(&self, _: &str, _: speedyspec_admin_contracts::AdminContext) -> bool {
        unimplemented!()
    }
    fn set_data_exit_answer(&self, _: Option<speedyspec_admin_shell::DataExitAnswer>) {
        unimplemented!()
    }
    fn captured_assets(
        &self,
        _: speedyspec_wp_scripts_contracts::DependencyKind,
        _: &[String],
    ) -> Vec<speedyspec_admin_contracts::CapturedAsset> {
        unimplemented!()
    }
    fn ajax_url(&self) -> String {
        unimplemented!()
    }
    fn number_format(&self) -> (String, String) {
        unimplemented!()
    }
    fn snapshot_globals(&self, _: &[&str]) -> speedyspec_admin_shell::RestoreGlobals {
        unimplemented!()
    }
    fn set_screen_exit_answer(&self, _: Option<speedyspec_admin_shell::ScreenExitAnswer>) {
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
    helper_stubs!();
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

/// A hook fired: its name, its arguments and the user given with them.
type Fired = (String, Vec<Value>, Option<i64>);

#[derive(Default)]
struct FakeHooks {
    filters: RefCell<HashMap<String, Value>>,
    failures: RefCell<HashMap<String, ShellFailure>>,
    fired: RefCell<Vec<Fired>>,
}

impl FakeHooks {
    fn run(&self, hook: &str, args: &[Value], user: Option<i64>) -> Result<Value, ShellFailure> {
        self.fired
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec(), user));
        if let Some(failure) = self.failures.borrow().get(hook) {
            return Err(failure.clone());
        }
        Ok(self
            .filters
            .borrow()
            .get(hook)
            .cloned()
            .unwrap_or_else(|| args.first().cloned().unwrap_or(Value::Null)))
    }
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.run(hook, args, None)
    }
    fn do_action(&self, hook: &str, args: &[Value]) -> Result<(), ShellFailure> {
        self.run(hook, args, None).map(drop)
    }
    fn apply_filters_with_user(
        &self,
        hook: &str,
        args: &[Value],
        user: UserId,
    ) -> Result<Value, ShellFailure> {
        self.run(hook, args, Some(user.0))
    }
}

// ---- The world ---------------------------------------------------------------------------------------------------

struct World {
    identity: Rc<FakeIdentity>,
    pages: Rc<MemoryPageRegistry>,
    options: Rc<FakeOptions>,
    capabilities: Rc<FakeCapabilities>,
    sites: Rc<FakeSites>,
    auth: Option<Rc<FakeAuth>>,
    tokens: Option<Rc<FakeTokens>>,
    users: bool,
    profiles: bool,
    nonces: bool,
    cookies: Rc<FakeCookies>,
    helpers: Rc<FakeHelpers>,
    hooks: Rc<FakeHooks>,
    multisite: bool,
}

impl World {
    fn new() -> World {
        let site = Rc::new(Cell::new(1));
        let identity = Rc::new(FakeIdentity {
            site: site.clone(),
            ..FakeIdentity::default()
        });
        identity.grant(7, 1, &["read", "edit_posts", "manage_options"]);
        World {
            identity,
            pages: Rc::new(MemoryPageRegistry::new()),
            options: Rc::new(FakeOptions::default()),
            capabilities: Rc::new(FakeCapabilities::default()),
            sites: Rc::new(FakeSites {
                site,
                stack: RefCell::new(Vec::new()),
                blogs: Vec::new(),
            }),
            auth: Some(Rc::new(FakeAuth::default())),
            tokens: Some(Rc::new(FakeTokens::default())),
            users: true,
            profiles: true,
            nonces: true,
            cookies: Rc::new(FakeCookies::default()),
            helpers: Rc::new(FakeHelpers::default()),
            hooks: Rc::new(FakeHooks::default()),
            multisite: false,
        }
    }

    fn ports(&self) -> ShellPorts {
        ShellPorts {
            identity: self.identity.clone(),
            pages: self.pages.clone(),
            routes: Rc::new(speedyspec_admin::MemoryRouteRegistry::new()),
            menu: Rc::new(Unused),
            options: self.options.clone(),
            meta: Rc::new(meta_support::UnusedMeta),
            users: self.users.then(|| Rc::new(FakeUsers) as Rc<dyn Users>),
            profiles: self
                .profiles
                .then(|| Rc::new(FakeProfiles) as Rc<dyn UserProfiles>),
            capabilities: Some(self.capabilities.clone()),
            user_sites: Some(self.sites.clone()),
            auth: self.auth.clone().map(|a| a as Rc<dyn Authentication>),
            tokens: self.tokens.clone().map(|t| t as Rc<dyn SessionTokens>),
            changes: None,
            nonces: self.nonces.then(|| Rc::new(FakeNonces) as Rc<dyn Nonces>),
            sites: Some(self.sites.clone()),
            settings_allowed: None,
            settings_errors: None,
            text_domains: None,
            translation_files: Rc::new(i18n_support::UnusedFiles),
            screens: None,
            scripts: None,
            styles: None,
            modules: None,
            classic: Rc::new(Unused),
            classic_admin: Rc::new(Unused),
            cookies: self.cookies.clone(),
            helpers: self.helpers.clone(),
            hooks: self.hooks.clone(),
            multisite: self.multisite,
            runtime_version: "0.0.0-test",
            database: Rc::new(DatabaseUp),
            members: None,
            token_scopes: None,
            read_only: Rc::new(|| false),
        }
    }

    /// The routes the registrar registers, over this world's ports.
    fn routes(self: &Rc<Self>) -> Vec<AdminRoute> {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        routes.routes()
    }

    /// Calls the route that answers `method` on `route` (plain, or the operation's handler).
    fn call(self: &Rc<Self>, call: AdminCall) -> Result<AdminReply, AdminError> {
        let route = self
            .routes()
            .into_iter()
            .find(|r| r.name == call.route)
            .expect("a shell route");
        assert!(route.methods.contains(&call.method), "{:?}", call.method);
        match &route.handler {
            RouteHandler::Plain(handler) => handler.handle(&call),
            RouteHandler::Operation(name) => {
                let world = self.clone();
                let operation = shell_operations(Rc::new(move || world.ports()))
                    .into_iter()
                    .find(|o| o.spec.name.as_str() == name)
                    .expect("the operation");
                assert!(operation.spec.exposed_on("rest"));
                assert!(!operation.spec.exposed_on("abilities"));
                assert!(!operation.spec.exposed_on("xmlrpc"));
                operation.handler.handle(&call)
            }
        }
    }

    fn auth(&self) -> &FakeAuth {
        self.auth.as_deref().expect("auth bound")
    }

    fn cookies(&self) -> Vec<String> {
        self.cookies.0.borrow().clone()
    }

    fn add_page(&self, path: &str, capability: &str, component: &str, parts: &[&str]) {
        self.pages
            .register(page(path, capability, component, parts, None))
            .unwrap();
    }
}

fn page(
    path: &str,
    capability: &str,
    component: &str,
    parts: &[&str],
    filter: Option<Rc<dyn PageCapabilityFilter>>,
) -> AdminPage {
    AdminPage {
        path: AdminPath::new(path).unwrap(),
        title: path.into(),
        capability: capability.into(),
        capability_filter: filter,
        component: ComponentId::new(component).unwrap(),
        module: None,
        menu: None,
        menu_current: None,
        text_domains: vec![],
        script_translations: vec![],
        parts: parts.iter().map(|p| ContractId::new(p).unwrap()).collect(),
        data: PageData::None,
        writes: vec![],
        legacy_queries: vec![],
        screen_setup: None,
        screen_scripts: None,
        screen_render: None,
    }
}

fn request(route: &str, method: RestMethod) -> AdminCall {
    AdminCall {
        route: RouteName::new(route).unwrap(),
        method,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: Value::Map(Default::default()),
        user: None,
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

fn get() -> AdminCall {
    request("ss-admin-api/session", RestMethod::Get)
}

fn delete() -> AdminCall {
    request("ss-admin-api/session", RestMethod::Delete)
}

fn post(body: &[(&str, Value)]) -> AdminCall {
    let mut call = request(SESSION_CREATE, RestMethod::Post);
    call.body = Value::map(body.iter().cloned());
    call
}

fn sign_in_body() -> Vec<(&'static str, Value)> {
    vec![
        ("username", Value::from("ada")),
        ("password", Value::from("right")),
    ]
}

fn with_header(mut call: AdminCall, name: &str, value: &str) -> AdminCall {
    call.headers.insert(name.to_owned(), vec![value.to_owned()]);
    call
}

fn error_of(result: Result<AdminReply, AdminError>) -> (String, String, u16) {
    match result {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => (code, message, status),
        Err(AdminError::Unavailable { area }) => ("unavailable".into(), area, 501),
        Ok(reply) => (
            reply.body.get("code").map(text).unwrap_or_default(),
            reply.body.get("message").map(text).unwrap_or_default(),
            reply.status,
        ),
        Err(other) => panic!("{other}"),
    }
}

fn text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => format!("{other:?}"),
    }
}

fn json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => (*b).into(),
        Value::Int(i) => (*i).into(),
        Value::Float(f) => (*f).into(),
        Value::String(s) => s.clone().into(),
        Value::List(items) => items.iter().map(json).collect(),
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), json(v))).collect(),
        other => format!("{other:?}").into(),
    }
}

fn ok(result: Result<AdminReply, AdminError>) -> serde_json::Value {
    let reply = result.expect("answered");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    json(&reply.body)
}

// ---- GET ---------------------------------------------------------------------------------------------------------

#[test]
fn get_signed_out_401() {
    let world = Rc::new(World::new());
    assert_eq!(
        error_of(world.call(get())),
        (
            "rest_not_logged_in".into(),
            "You are not currently logged in.".into(),
            401
        )
    );
}

#[test]
fn get_cookie_same_origin_signs_in() {
    let world = Rc::new(World::new());
    world.add_page("index.php", "read", "core/dashboard", &[]);
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert(LOGGED_IN.into(), "logged-7".into());
    let got = ok(world.call(with_header(get(), "sec_fetch_site", "same-origin")));
    assert_eq!(
        got,
        serde_json::json!({
            "user": {"id": 7, "name": "User 7", "avatar": "https://avatar.test/7"},
            "nonce": "nonce-wp_rest",
            "components": ["core/dashboard"],
        })
    );
    assert_eq!(world.helpers.current_user.get(), 7);
}

#[test]
fn get_cross_site_fetch_does_not_read_cookie() {
    let world = Rc::new(World::new());
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert(LOGGED_IN.into(), "logged-7".into());
    for call in [
        with_header(get(), "sec_fetch_site", "cross-site"),
        with_header(get(), "sec_fetch_site", "same-site"),
        with_header(get(), "origin", "https://evil.test"),
        with_header(get(), "origin", ""),
        // The admin's own origin is not enough for a cookie-only GET: only signing in is widened.
        with_header(
            with_header(get(), "origin", ADMIN_ORIGIN),
            "sec_fetch_site",
            "cross-site",
        ),
        {
            let mut jsonp = get();
            jsonp.query.insert("_jsonp".into(), Value::from("cb"));
            jsonp
        },
    ] {
        assert_eq!(error_of(world.call(call)).2, 401);
    }
    assert_eq!(world.helpers.current_user.get(), 0);
}

#[test]
fn get_with_bearer() {
    let world = Rc::new(World::new());
    let mut call = with_header(get(), "authorization", "Bearer jwt.7.verifier-7");
    // The bearer authenticator made user 7 the caller; the route reads no cookie.
    call.user = Some(7);
    let got = ok(world.call(call));
    assert_eq!(got["user"]["id"], 7);
    assert_eq!(got["nonce"], "nonce-wp_rest");
}

#[test]
fn get_unbound_users_and_nonces_are_unavailable() {
    let mut world = World::new();
    world.users = false;
    world.profiles = false;
    world.nonces = false;
    let world = Rc::new(world);
    let mut call = get();
    call.user = Some(7);
    let got = ok(world.call(call));
    assert_eq!(
        got["user"],
        serde_json::json!({"id": 7, "name": "", "avatar": ""})
    );
    assert_eq!(got["nonce"], serde_json::Value::Null);
    assert_eq!(got["unavailable"], serde_json::json!(["users", "nonces"]));
}

#[test]
fn get_name_from_users_and_avatar_from_profiles() {
    // The display name is the `wp_users` row's, through the users surface; the avatar is the profiles port's. Either
    // unbound leaves its own field empty and `users` unavailable once.
    let mut world = World::new();
    world.profiles = false;
    let world = Rc::new(world);
    let mut call = get();
    call.user = Some(7);
    let got = ok(world.call(call));
    assert_eq!(
        got["user"],
        serde_json::json!({"id": 7, "name": "User 7", "avatar": ""})
    );
    assert_eq!(got["unavailable"], serde_json::json!(["users"]));

    let mut world = World::new();
    world.users = false;
    let world = Rc::new(world);
    let mut call = get();
    call.user = Some(7);
    let got = ok(world.call(call));
    assert_eq!(
        got["user"],
        serde_json::json!({"id": 7, "name": "", "avatar": "https://avatar.test/7"})
    );
    assert_eq!(got["unavailable"], serde_json::json!(["users"]));
}

#[test]
fn carrier_cookie_does_not_authenticate_rest() {
    let world = Rc::new(World::new());
    // The carrier cookie is the gate's alone: a signed-out request carrying it is still signed out.
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert("ss_admin_session_hash".into(), "jwt.7.verifier-7".into());
    assert_eq!(
        error_of(world.call(with_header(get(), "sec_fetch_site", "same-origin"))).2,
        401
    );
}

// ---- Components --------------------------------------------------------------------------------------------------

/// Records the pages whose capability callback ran.
struct Recorded {
    path: &'static str,
    calls: Rc<RefCell<Vec<&'static str>>>,
}

impl PageCapabilityFilter for Recorded {
    fn capability(&self, capability: &str) -> String {
        self.calls.borrow_mut().push(self.path);
        capability.to_owned()
    }
}

#[test]
fn components_static_first_and_sorted() {
    let world = World::new();
    let calls = Rc::new(RefCell::new(Vec::new()));
    let recorded = |path: &'static str| -> Option<Rc<dyn PageCapabilityFilter>> {
        Some(Rc::new(Recorded {
            path,
            calls: calls.clone(),
        }))
    };
    // Registered first, but checked after the plain pages; its component is listed by then, so it is never checked.
    world
        .pages
        .register(page(
            "guide.php",
            "read",
            "core/tools",
            &[],
            recorded("guide.php"),
        ))
        .unwrap();
    world
        .pages
        .register(page(
            "tools.php",
            "read",
            "core/tools",
            &["core/widget-b"],
            None,
        ))
        .unwrap();
    world
        .pages
        .register(page(
            "acme.php",
            "read",
            "acme/page",
            &[],
            recorded("acme.php"),
        ))
        .unwrap();
    world.add_page("index.php", "read", "core/dashboard", &["core/widget-a"]);
    world.add_page("options-general.php", "manage_network", "core/options", &[]);
    world.add_page("network/sites.php", "read", "core/network-sites", &[]);
    world.add_page("odd.php", "read", "Core/Odd", &[]);
    assert_eq!(
        page_components(&world.ports(), UserId(7)),
        [
            "acme/page",
            "core/dashboard",
            "core/tools",
            "core/widget-a",
            "core/widget-b"
        ]
    );
    assert_eq!(*calls.borrow(), ["acme.php"]);
}

#[test]
fn components_skip_object_meta_caps() {
    let world = World {
        helpers: Rc::new(FakeHelpers {
            meta_caps: vec!["edit_product".into()],
            ..FakeHelpers::default()
        }),
        ..World::new()
    };
    world
        .identity
        .grant(7, 1, &["edit_post", "edit_product", "edit_term"]);
    world.add_page("post.php", "edit_post", "core/post", &[]);
    world.add_page("term.php", "edit_term", "core/term", &[]);
    world.add_page("product.php", "edit_product", "acme/product", &[]);
    world.add_page("index.php", "read", "core/dashboard", &[]);
    assert_eq!(
        page_components(&world.ports(), UserId(7)),
        ["core/dashboard"]
    );
    assert!(
        !world
            .identity
            .checked
            .borrow()
            .iter()
            .any(|c| c.starts_with("edit_"))
    );
}

#[test]
fn components_union_over_sites_and_super_admins_get_all() {
    let mut world = World::new();
    world.multisite = true;
    world.sites = Rc::new(FakeSites {
        site: world.identity.site.clone(),
        stack: RefCell::new(Vec::new()),
        blogs: vec![
            UserSite {
                id: 1,
                name: "Main".into(),
            },
            UserSite {
                id: 2,
                name: "Second".into(),
            },
        ],
    });
    world.identity.grant(7, 2, &["manage_options"]);
    world.add_page("index.php", "read", "core/dashboard", &[]);
    world.add_page("options-general.php", "manage_options", "core/options", &[]);
    world.add_page("plugins.php", "activate_plugins", "core/plugins", &[]);
    world.add_page(
        "network/sites.php",
        "manage_sites",
        "core/network-sites",
        &[],
    );
    let ports = world.ports();
    assert_eq!(
        page_components(&ports, UserId(7)),
        ["core/dashboard", "core/options"]
    );
    assert_eq!(world.sites.site.get(), 1, "the current site is restored");
    let world = World {
        capabilities: Rc::new(FakeCapabilities {
            super_admins: vec![9],
        }),
        ..world
    };
    assert_eq!(
        page_components(&world.ports(), UserId(9)),
        [
            "core/dashboard",
            "core/network-sites",
            "core/options",
            "core/plugins"
        ]
    );
}

// ---- POST --------------------------------------------------------------------------------------------------------

#[test]
fn post_disallowed_origin_403() {
    let world = Rc::new(World::new());
    for call in [
        with_header(post(&sign_in_body()), "origin", "https://evil.test"),
        with_header(post(&sign_in_body()), "origin", ""),
        with_header(post(&sign_in_body()), "sec_fetch_site", "cross-site"),
        with_header(
            with_header(post(&sign_in_body()), "origin", SITE),
            "sec_fetch_site",
            "same-site",
        ),
        {
            let mut jsonp = post(&sign_in_body());
            jsonp.query.insert("_jsonp".into(), Value::from("cb"));
            jsonp
        },
    ] {
        assert_eq!(
            error_of(world.call(call)),
            (
                "rest_forbidden".into(),
                "Sorry, you are not allowed to sign in from this origin.".into(),
                403
            )
        );
    }
    assert!(world.auth().signed.borrow().is_empty());
}

#[test]
fn post_bad_password_401_message_stripped() {
    let world = Rc::new(World::new());
    let call = post(&[
        ("username", Value::from("ada")),
        ("password", Value::from("wrong")),
    ]);
    assert_eq!(
        error_of(world.call(call)),
        (
            "incorrect_password".into(),
            "Error: The password you entered for the username ada is incorrect. Lost your password?".into(),
            401
        )
    );
    assert!(world.cookies().is_empty());
}

#[test]
fn post_success_next_and_session() {
    let world = Rc::new(World::new());
    world.add_page("index.php", "read", "core/dashboard", &[]);
    world
        .options
        .values
        .borrow_mut()
        .insert("admin_email_lifespan".into(), HookValue::Int(NOW + 100));
    let mut body = sign_in_body();
    body.push(("redirect_to", Value::from("edit.php?post_type=page")));
    body.push(("remember", Value::from("true")));
    let got = ok(world.call(post(&body)));
    assert_eq!(got["user"]["id"], 7);
    assert_eq!(got["nonce"], "nonce-wp_rest");
    assert_eq!(got["components"], serde_json::json!(["core/dashboard"]));
    assert_eq!(
        got["next"],
        serde_json::json!({"redirect": "edit.php?post_type=page", "location": null, "verifyAdminEmail": null})
    );
    let fired = world.hooks.fired.borrow();
    let login_redirect = fired.iter().find(|(h, ..)| h == "login_redirect").unwrap();
    assert_eq!(
        login_redirect.1,
        [
            Value::from(format!("{ADMIN}edit.php?post_type=page")),
            Value::from("edit.php?post_type=page")
        ]
    );
    assert_eq!(login_redirect.2, Some(7));
    assert!(world.auth().signed.borrow()[0].remember);
    assert_eq!(world.helpers.current_user.get(), 7);
}

#[test]
fn post_due_admin_email_and_default_targets() {
    // Due: no lifespan stored, the user may manage options.
    let world = Rc::new(World::new());
    let got = ok(world.call(post(&sign_in_body())));
    assert_eq!(
        got["next"]["verifyAdminEmail"],
        serde_json::json!({"redirectTo": ADMIN})
    );
    assert_eq!(got["next"]["redirect"], "");
    // Not due, and the user cannot edit posts: Profile.
    let world = Rc::new(World::new());
    world
        .identity
        .caps
        .borrow_mut()
        .insert((7, 1), vec!["read".into()]);
    let got = ok(world.call(post(&sign_in_body())));
    assert_eq!(
        got["next"],
        serde_json::json!({"redirect": "profile.php", "location": null, "verifyAdminEmail": null})
    );
    // An address off the site gives the admin.
    let world = Rc::new(World::new());
    world
        .hooks
        .filters
        .borrow_mut()
        .insert("login_redirect".into(), Value::from("https://evil.test/"));
    world
        .hooks
        .filters
        .borrow_mut()
        .insert("admin_email_check_interval".into(), Value::Int(0));
    let got = ok(world.call(post(&sign_in_body())));
    assert_eq!(got["next"]["redirect"], "");
}

#[test]
fn post_auth_unbound_501() {
    let mut world = World::new();
    world.auth = None;
    let world = Rc::new(world);
    assert_eq!(
        error_of(world.call(post(&sign_in_body()))),
        ("unavailable".into(), "auth".into(), 501)
    );
    let mut world = World::new();
    world.tokens = None;
    let world = Rc::new(world);
    assert_eq!(
        error_of(world.call(post(&sign_in_body()))),
        ("unavailable".into(), "auth".into(), 501)
    );
    assert!(world.auth().signed.borrow().is_empty());
}

#[test]
fn post_returns_jwt_and_expires() {
    let world = Rc::new(World::new());
    let got = ok(world.call(post(&sign_in_body())));
    assert_eq!(got["token"], "jwt.7.verifier-7");
    assert_eq!(got["expires"], EXPIRES);
    assert_eq!(
        *world.tokens.as_ref().unwrap().issued.borrow(),
        [SessionMethod::Password]
    );
}

#[test]
fn post_token_failure_500_signs_no_one_in() {
    let world = Rc::new(World::new());
    world.tokens.as_ref().unwrap().fail.set(true);
    assert_eq!(error_of(world.call(post(&sign_in_body()))).2, 500);
    assert_eq!(
        *world.auth().ended.borrow(),
        [(UserId(7), "verifier-7".to_owned())]
    );
    assert!(world.cookies().is_empty());
    assert_eq!(world.helpers.current_user.get(), 0);
}

#[test]
fn cross_site_gets_no_cookies() {
    let world = Rc::new(World::new());
    let call = with_header(
        with_header(post(&sign_in_body()), "origin", ADMIN_ORIGIN),
        "sec_fetch_site",
        "cross-site",
    );
    let got = ok(world.call(call));
    assert_eq!(got["token"], "jwt.7.verifier-7");
    assert!(!world.auth().signed.borrow()[0].cookies);
    assert!(world.cookies().is_empty());
}

#[test]
fn same_site_gets_token_and_only_the_carrier_cookie() {
    let world = Rc::new(World::new());
    let reply = world
        .call(with_header(post(&sign_in_body()), "origin", SITE))
        .unwrap();
    assert!(reply.headers.is_empty(), "no cookie in the reply's headers");
    // The JWT is the session: signing on asks for no WordPress cookies, even same-site.
    assert!(!world.auth().signed.borrow()[0].cookies);
    assert!(world.auth().signed.borrow()[0].secure);
    assert_eq!(
        world.cookies(),
        [
            "ss_admin_session_hash=jwt.7.verifier-7; Path=/; HttpOnly; Secure; SameSite=Lax"
                .to_owned()
        ]
    );
}

/// A named sign-on request.
type Way = (&'static str, fn() -> AdminCall);

/// Every way of signing on, against an `Authentication` that answers WordPress's cookies anyway: none is sent.
#[test]
fn sign_on_never_sends_a_wordpress_cookie() {
    let ways: [Way; 3] = [
        ("same-site", || {
            with_header(post(&sign_in_body()), "origin", SITE)
        }),
        ("cross-site", || {
            with_header(
                with_header(post(&sign_in_body()), "origin", ADMIN_ORIGIN),
                "sec_fetch_site",
                "cross-site",
            )
        }),
        ("application password", || {
            let mut call = with_header(post(&[]), "authorization", "Basic YWRhOnh4eHg=");
            call.user = Some(7);
            call
        }),
    ];
    for (way, call) in ways {
        let world = Rc::new(World::new());
        world.auth().always_cookies.set(true);
        *world.helpers.app_password.borrow_mut() = Some("uuid-1".into());
        let got = ok(world.call(call()));
        assert_eq!(got["token"], "jwt.7.verifier-7", "{way}");
        let wordpress: Vec<String> = world
            .cookies()
            .into_iter()
            .filter(|line| line.to_ascii_lowercase().starts_with("wordpress"))
            .collect();
        assert!(wordpress.is_empty(), "{way}: {wordpress:?}");
    }
}

#[test]
fn application_password_session() {
    let world = Rc::new(World::new());
    *world.helpers.app_password.borrow_mut() = Some("uuid-1".into());
    let mut call = with_header(post(&[]), "authorization", "Basic YWRhOnh4eHg=");
    call.user = Some(7);
    let got = ok(world.call(call));
    assert_eq!(got["token"], "jwt.7.verifier-7");
    assert_eq!(
        *world.auth().app_sessions.borrow(),
        [(UserId(7), "uuid-1".to_owned())]
    );
    assert_eq!(
        *world.tokens.as_ref().unwrap().issued.borrow(),
        [SessionMethod::ApplicationPassword {
            uuid: "uuid-1".into()
        }]
    );
    assert!(world.auth().signed.borrow().is_empty());
}

#[test]
fn no_credentials_400() {
    let world = Rc::new(World::new());
    let reply = world.call(post(&[])).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        json(&reply.body),
        serde_json::json!({
            "code": "rest_missing_callback_param",
            "message": "Missing parameter(s): username, password",
            "data": {"status": 400, "params": ["username", "password"]},
        })
    );
    let reply = world
        .call(post(&[("username", Value::from("ada"))]))
        .unwrap();
    assert_eq!(
        json(&reply.body)["data"]["params"],
        serde_json::json!(["password"])
    );
    // Arguments are checked before the origin, as WordPress validates before the permission callback.
    let reply = world
        .call(with_header(
            post(&[
                ("username", Value::from("ada")),
                ("password", Value::from("right")),
                ("site", Value::from("x")),
            ]),
            "origin",
            "https://evil.test",
        ))
        .unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(json(&reply.body)["code"], "rest_invalid_param");
    assert_eq!(
        json(&reply.body)["data"]["params"]["site"],
        "site is not of type integer."
    );
    let reply = world
        .call(post(&[
            ("username", Value::from("ada")),
            ("password", Value::from("right")),
            ("site", Value::Int(4)),
        ]))
        .unwrap();
    assert_eq!(json(&reply.body)["message"], "Invalid parameter(s): site");
}

// ---- DELETE ------------------------------------------------------------------------------------------------------

#[test]
fn delete_bearer_ends_session() {
    let world = Rc::new(World::new());
    let mut call = with_header(delete(), "authorization", "Bearer jwt.7.verifier-7");
    call.user = Some(7);
    let reply = world.call(call).unwrap();
    assert_eq!(reply.status, 204);
    assert_eq!(
        *world.auth().ended.borrow(),
        [(UserId(7), "verifier-7".to_owned())]
    );
    assert!(
        world.auth().logged_out.borrow().is_empty(),
        "the cookie session stays"
    );
}

#[test]
fn bearer_authenticates_then_stops_after_delete() {
    let world = Rc::new(World::new());
    let tokens = world.tokens.clone().unwrap();
    *tokens.auth.borrow_mut() = world.auth.clone();
    let token = ok(world.call(post(&sign_in_body())))["token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(tokens.verify(&token).map(|c| c.user), Ok(UserId(7)));
    let mut call = with_header(delete(), "authorization", &format!("Bearer {token}"));
    call.user = Some(7);
    assert_eq!(world.call(call).unwrap().status, 204);
    assert_eq!(
        tokens.verify(&token).map(|c| c.user),
        Err(TokenRejected::SessionEnded)
    );
}

#[test]
fn delete_204_and_cookies() {
    let world = Rc::new(World::new());
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert("ss_admin_session_hash".into(), "jwt.7.verifier-7".into());
    let mut call = with_header(delete(), "sec_fetch_site", "same-origin");
    // A cookie-authenticated caller (with its nonce).
    call.user = Some(7);
    let reply = world.call(call).unwrap();
    assert_eq!(reply.status, 204);
    assert_eq!(reply.body, Value::Null);
    assert!(
        reply.headers.is_empty(),
        "cookies go through PHP, never the reply"
    );
    assert_eq!(
        *world.auth().ended.borrow(),
        [(UserId(7), "verifier-7".to_owned())]
    );
    assert_eq!(*world.auth().logged_out.borrow(), [UserId(7)]);
    assert_eq!(
        world.cookies(),
        [
            "ss_admin_session_hash=deleted; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT; Max-Age=0; HttpOnly; Secure; SameSite=Lax"
                .to_owned(),
            "wordpress_sec_hash=+; expires=Thu, 01 Jan 1970 00:00:01 GMT; path=/wp-admin".to_owned(),
            format!("{LOGGED_IN}=+; expires=Thu, 01 Jan 1970 00:00:01 GMT; path=/"),
        ]
    );
}

#[test]
fn delete_signed_out_401_and_unbound_501() {
    let world = Rc::new(World::new());
    assert_eq!(error_of(world.call(delete())).2, 401);
    // A cross-site request's carrier cookie ends nothing.
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert("ss_admin_session_hash".into(), "jwt.7.verifier-7".into());
    assert_eq!(
        error_of(world.call(with_header(delete(), "sec_fetch_site", "cross-site"))).2,
        401
    );
    assert!(world.auth().ended.borrow().is_empty());
    let mut world = World::new();
    world.auth = None;
    let world = Rc::new(world);
    let mut call = delete();
    call.user = Some(7);
    assert_eq!(
        error_of(world.call(call)),
        ("unavailable".into(), "auth".into(), 501)
    );
}

/// As WordPress's permission check: a request that carries no session at all is 401 before anything needs the auth
/// area, so a signed-out `DELETE` answers the same whether Authentication is bound or not.
#[test]
fn delete_signed_out_401_while_auth_unbound() {
    let mut world = World::new();
    world.auth = None;
    let world = Rc::new(world);
    let (code, _, status) = error_of(world.call(delete()));
    assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401));
    // A bearer or a carrier cookie may name a session to end: those still need the area.
    assert_eq!(
        error_of(world.call(with_header(delete(), "authorization", "Bearer a.b.c"))),
        ("unavailable".into(), "auth".into(), 501)
    );
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert("ss_admin_session_hash".into(), "jwt.7.verifier-7".into());
    assert_eq!(
        error_of(world.call(delete())),
        ("unavailable".into(), "auth".into(), 501)
    );
}

// ---- Admin email -------------------------------------------------------------------------------------------------

fn admin_email(action: &str, redirect_to: &str, user: Option<u64>) -> AdminCall {
    let mut call = request(SESSION_ADMIN_EMAIL, RestMethod::Post);
    call.body = Value::map([
        ("action", Value::from(action)),
        ("redirect_to", Value::from(redirect_to)),
    ]);
    call.user = user;
    call
}

#[test]
fn admin_email_confirm_sets_lifespan() {
    let world = Rc::new(World::new());
    let got = ok(world.call(admin_email("confirm", "", Some(7))));
    assert_eq!(got, serde_json::json!({"redirect": "", "location": null}));
    assert_eq!(
        *world.options.writes.borrow(),
        [(
            "admin_email_lifespan".to_owned(),
            HookValue::Int(NOW + 6 * 30 * 86_400)
        )]
    );
    let got = ok(world.call(admin_email("remind", &format!("{ADMIN}edit.php"), Some(7))));
    assert_eq!(
        got,
        serde_json::json!({"redirect": "edit.php?admin_email_remind_later=1", "location": null})
    );
    assert_eq!(
        world.options.writes.borrow()[1],
        (
            "admin_email_lifespan".to_owned(),
            HookValue::Int(NOW + 3 * 86_400)
        )
    );
    // An interval filtered to 0 stores nothing.
    let world = Rc::new(World::new());
    world
        .hooks
        .filters
        .borrow_mut()
        .insert("admin_email_check_interval".into(), Value::Int(0));
    ok(world.call(admin_email("confirm", "", Some(7))));
    assert!(world.options.writes.borrow().is_empty());
}

#[test]
fn admin_email_needs_manage_options() {
    let world = Rc::new(World::new());
    world.identity.grant(8, 1, &["read"]);
    assert_eq!(
        error_of(world.call(admin_email("confirm", "", Some(8)))),
        (
            "rest_forbidden".into(),
            "Sorry, you are not allowed to do that.".into(),
            403
        )
    );
    assert_eq!(
        error_of(world.call(admin_email("confirm", "", None))).2,
        401
    );
    let reply = world.call(admin_email("later", "", Some(7))).unwrap();
    assert_eq!(reply.status, 400);
    assert_eq!(
        json(&reply.body)["data"]["params"]["action"],
        "action is not one of confirm and remind."
    );
    assert!(world.options.writes.borrow().is_empty());
}

// ---- Review round 1 ----------------------------------------------------------------------------------------------

#[test]
fn remembered_sign_in_carrier_cookie_expires_with_the_session() {
    let world = Rc::new(World::new());
    let mut body = sign_in_body();
    body.push(("remember", Value::Bool(true)));
    world
        .call(with_header(post(&body), "origin", SITE))
        .unwrap();
    assert_eq!(
        world.cookies().last().unwrap(),
        "ss_admin_session_hash=jwt.7.verifier-7; Path=/; Expires=Sun, 17 Jan 2027 08:00:00 GMT; HttpOnly; Secure; SameSite=Lax"
    );
}

#[test]
fn throwing_login_redirect_fails_the_sign_in() {
    let world = Rc::new(World::new());
    world.hooks.failures.borrow_mut().insert(
        "login_redirect".into(),
        ShellFailure::Thrown {
            detail: "RuntimeException: boom".into(),
        },
    );
    assert_eq!(
        error_of(world.call(with_header(post(&sign_in_body()), "origin", SITE))),
        (
            "internal_server_error".into(),
            "There has been a critical error on this website.".into(),
            500
        )
    );
    // Nobody stays signed in: the session ends and no cookie is sent.
    assert_eq!(
        *world.auth().ended.borrow(),
        [(UserId(7), "verifier-7".to_owned())]
    );
    assert!(world.cookies().is_empty());
}

#[test]
fn dying_login_redirect_answers_the_die() {
    let world = Rc::new(World::new());
    world.hooks.failures.borrow_mut().insert(
        "login_redirect".into(),
        ShellFailure::Died {
            message: "Not today.".into(),
            status: 403,
        },
    );
    assert_eq!(
        error_of(world.call(post(&sign_in_body()))),
        ("wp_die".into(), "Not today.".into(), 403)
    );
    assert_eq!(world.auth().ended.borrow().len(), 1);
}

#[test]
fn helper_failure_after_issue_ends_the_session() {
    let world = Rc::new(World::new());
    *world.helpers.failure.borrow_mut() = Some(ShellFailure::Thrown {
        detail: "admin_url filter threw".into(),
    });
    assert_eq!(
        error_of(world.call(with_header(post(&sign_in_body()), "origin", SITE))).2,
        500
    );
    assert_eq!(
        *world.auth().ended.borrow(),
        [(UserId(7), "verifier-7".to_owned())]
    );
    assert!(world.cookies().is_empty());
}

#[test]
fn dying_interval_filter_answers_the_die() {
    let world = Rc::new(World::new());
    world.hooks.failures.borrow_mut().insert(
        "admin_email_check_interval".into(),
        ShellFailure::Died {
            message: "Interval refused.".into(),
            status: 500,
        },
    );
    assert_eq!(
        error_of(world.call(admin_email("confirm", "", Some(7)))),
        ("wp_die".into(), "Interval refused.".into(), 500)
    );
    assert!(world.options.writes.borrow().is_empty());
}

#[test]
fn delete_bearer_with_wordpress_cookie_also_logs_out() {
    let world = Rc::new(World::new());
    world
        .helpers
        .cookies
        .borrow_mut()
        .insert(LOGGED_IN.into(), "logged-7".into());
    let mut call = with_header(delete(), "authorization", "Bearer jwt.7.verifier-7");
    call.user = Some(7);
    assert_eq!(world.call(call).unwrap().status, 204);
    assert_eq!(
        *world.auth().ended.borrow(),
        [(UserId(7), "verifier-7".to_owned())]
    );
    assert_eq!(*world.auth().logged_out.borrow(), [UserId(7)]);
    assert_eq!(world.cookies().len(), 2, "wp_logout()'s cookies");
}
