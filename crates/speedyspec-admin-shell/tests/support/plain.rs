//! A world of fakes for the plain `translations` and `sites` routes: translation files in memory, the text domain
//! directories, a script registry, the super admins, a user's sites, and the WordPress helpers those routes call.
#![allow(dead_code)]

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry, RedirectHelpers};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminPath, AdminReply, AdminRoute,
    CapturedAsset, ClassicAdmin, ClassicEnvironment, ComponentId, FormPost, MenuEntry, MenuSource,
    PageData, PageRegistry, RouteHandler, RouteName, RouteRegistry, ScreenEntry, ScreenScope,
};
use speedyspec_admin_members::MembersStore;
use speedyspec_admin_members_contracts::{
    Access, Connection, ConnectionSecrets, DatabaseConnection, Grant, InstallationId, Link, Member,
    MemberGrants, MemberId, MemberLinks, MemberRegistry, MembersError, NetworkFacts, NewMember,
    SecretRef, TokenConnection,
};
use speedyspec_admin_shell::{
    DataExitAnswer, DatabaseHealth, ResponseCookies, RestoreGlobals, ShellFailure, ShellHelpers,
    ShellHooks, ShellPorts, shell_registrar,
};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_secrets_contracts::Secret;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_i18n_contracts::{
    PortError, RawEntry, RawTranslations, ReadError, TextDomainDirectories, TranslationFileReader,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_scripts_contracts::{Dependencies, Dependency, DependencyKind};
use speedyspec_wp_sites_contracts::{MySites, UserSite};
use speedyspec_wp_users_contracts::{Capabilities, Sites, UserError, UserId};

pub const LANG: &str = "/wp/lang";
pub const TEMPLATE: &str = "/wp/themes/parent";
pub const STYLESHEET: &str = "/wp/themes/child";

// ---- Translation files ------------------------------------------------------------------------------------------

/// A translation file: its headers (names lower-cased) and its entries, plural forms joined by `\0`.
pub fn file(headers: &[(&str, &str)], entries: &[(&[u8], &[u8])]) -> RawTranslations {
    let mut raw = RawTranslations::default();
    for (name, value) in headers {
        raw.headers.push(((*name).to_owned(), (*value).to_owned()));
    }
    for (key, value) in entries {
        let k = raw.bytes.len() as u32;
        raw.bytes.extend_from_slice(key);
        let v = raw.bytes.len() as u32;
        raw.bytes.extend_from_slice(value);
        raw.entries.push(RawEntry {
            key: k..v,
            value: v..raw.bytes.len() as u32,
        });
    }
    raw
}

/// Files by path; a missing one is unreadable, one stored as `Err` fails to parse.
#[derive(Default)]
pub struct FakeFiles {
    pub files: RefCell<HashMap<PathBuf, Result<RawTranslations, ReadError>>>,
    pub read: RefCell<Vec<String>>,
}

impl TranslationFileReader for FakeFiles {
    fn read(&self, path: &Path) -> Result<RawTranslations, ReadError> {
        self.read.borrow_mut().push(path.display().to_string());
        self.files
            .borrow()
            .get(path)
            .cloned()
            .unwrap_or(Err(ReadError::Unreadable))
    }
}

/// `$wp_textdomain_registry`: a directory per domain and locale.
#[derive(Default)]
pub struct FakeDirectories {
    pub dirs: RefCell<HashMap<(String, String), String>>,
}

impl TextDomainDirectories for FakeDirectories {
    fn directory(&self, domain: &str, locale: &str) -> Result<Option<String>, PortError> {
        Ok(self
            .dirs
            .borrow()
            .get(&(domain.to_owned(), locale.to_owned()))
            .cloned())
    }
}

// ---- Scripts ----------------------------------------------------------------------------------------------------

/// The script registry: handles with a source and a translations path.
#[derive(Default)]
pub struct FakeScripts {
    pub registered: RefCell<Vec<(String, String, String)>>,
}

impl Dependencies for FakeScripts {
    fn kind(&self) -> DependencyKind {
        DependencyKind::Scripts
    }
    fn queue(&self) -> Vec<String> {
        Vec::new()
    }
    fn registered(&self, handle: &str) -> Option<Dependency> {
        self.registered
            .borrow()
            .iter()
            .find(|(h, _, _)| h == handle)
            .map(|(handle, src, path)| Dependency {
                handle: handle.clone(),
                src: src.clone(),
                deps: Vec::new(),
                ver: None,
                media: String::new(),
                data: String::new(),
                before: Vec::new(),
                after: Vec::new(),
                translations_path: path.clone(),
                conditional: String::new(),
                rtl_src: None,
                rtl_replace: false,
            })
    }
    fn load_order(&self, handles: &[String]) -> Vec<String> {
        handles.to_vec()
    }
    fn base_url(&self) -> String {
        "https://site.test".into()
    }
    fn content_url(&self) -> String {
        "https://site.test/wp-content".into()
    }
    fn translations(&self, _: &str) -> Option<String> {
        unimplemented!()
    }
}

// ---- Users and sites --------------------------------------------------------------------------------------------

/// The super admins.
#[derive(Default)]
pub struct FakeCapabilities {
    pub super_admins: RefCell<Vec<i64>>,
    pub asked: RefCell<Vec<i64>>,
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
        self.asked.borrow_mut().push(*user);
        Ok(self.super_admins.borrow().contains(user))
    }
}

/// The current blog.
pub struct FakeUserSites(pub u64);

impl Sites for FakeUserSites {
    fn is_multisite(&self) -> Result<bool, UserError> {
        unimplemented!()
    }
    fn current_blog_id(&self) -> Result<u64, UserError> {
        Ok(self.0)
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

/// The network's sites and their members.
#[derive(Default)]
pub struct FakeMySites {
    pub sites: RefCell<Vec<UserSite>>,
    pub members: RefCell<HashMap<i64, Vec<u64>>>,
}

impl FakeMySites {
    pub fn add(&self, id: u64, name: &str) {
        self.sites.borrow_mut().push(UserSite {
            id,
            name: name.into(),
        });
    }
}

impl MySites for FakeMySites {
    fn blogs_of_user(&self, user: UserId) -> Vec<UserSite> {
        let ids = self
            .members
            .borrow()
            .get(&user.0)
            .cloned()
            .unwrap_or_default();
        ids.iter()
            .filter_map(|id| self.sites.borrow().iter().find(|s| s.id == *id).cloned())
            .collect()
    }
    fn site(&self, id: u64) -> Option<UserSite> {
        self.sites.borrow().iter().find(|s| s.id == id).cloned()
    }
    fn home_url(&self, id: u64) -> String {
        format!("https://site{id}.test/")
    }
    fn rest_url(&self, id: u64) -> String {
        format!("https://site{id}.test/wp-json/")
    }
    fn switch_to(&self, _: u64) {
        unimplemented!()
    }
    fn restore(&self) {
        unimplemented!()
    }
}

// ---- The rest of the ports --------------------------------------------------------------------------------------

struct NoCapabilities;

impl Identity for NoCapabilities {
    fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
        false
    }
}

/// `blogname`.
pub struct FakeOptions(pub String);

impl Options for FakeOptions {
    fn get_option(&self, name: &str, _: Option<HookValue>) -> Result<HookValue, OptionsError> {
        assert_eq!(name, "blogname");
        Ok(HookValue::Str(self.0.clone()))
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

struct Unused;

impl MenuSource for Unused {
    fn entries(&self, _: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        unimplemented!()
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
        panic!("no cookie")
    }
}

impl DatabaseHealth for Unused {
    fn answers(&self) -> bool {
        unimplemented!()
    }
}

impl ShellHooks for Unused {
    fn apply_filters(&self, _: &str, _: &[Value]) -> Result<Value, ShellFailure> {
        panic!("the plain routes fire no hook")
    }
    fn do_action(&self, _: &str, _: &[Value]) -> Result<(), ShellFailure> {
        panic!("the plain routes fire no hook")
    }
    fn apply_filters_with_user(
        &self,
        _: &str,
        _: &[Value],
        _: UserId,
    ) -> Result<Value, ShellFailure> {
        panic!("the plain routes fire no hook")
    }
}

/// One `script_textdomain()` call: handle, src, domain, path, locale.
pub type ScriptCall = (String, String, String, String, String);

#[derive(Default)]
pub struct FakeHelpers {
    /// Script translations' JSON by handle and locale.
    pub script_json: RefCell<HashMap<(String, String), String>>,
    pub script_calls: RefCell<Vec<ScriptCall>>,
    pub failure: RefCell<Option<ShellFailure>>,
}

impl RedirectHelpers for FakeHelpers {
    fn admin_url(&self) -> String {
        unimplemented!()
    }
    fn validate_redirect(&self, _: &str) -> String {
        unimplemented!()
    }
}

impl ShellHelpers for FakeHelpers {
    fn translate(&self, text: &str) -> String {
        text.to_owned()
    }
    fn strip_tags(&self, _: &str) -> String {
        unimplemented!()
    }
    fn home_url(&self, path: &str) -> String {
        format!("https://site.test/{path}")
    }
    fn is_rtl(&self) -> bool {
        unimplemented!()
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
        unimplemented!()
    }
    fn post_type_meta_caps(&self) -> Vec<String> {
        unimplemented!()
    }
    fn html_entity_decode(&self, _: &str) -> String {
        unimplemented!()
    }
    fn admin_url_to(&self, _: &str) -> String {
        unimplemented!()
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
        unimplemented!()
    }
    fn number_format(&self) -> (String, String) {
        unimplemented!()
    }
    fn snapshot_globals(&self, _: &[&str]) -> RestoreGlobals {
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
        LANG.into()
    }
    fn template_directory(&self) -> String {
        TEMPLATE.into()
    }
    fn stylesheet_directory(&self) -> String {
        STYLESHEET.into()
    }
    fn script_textdomain(
        &self,
        handle: &str,
        src: &str,
        domain: &str,
        path: &str,
        locale: &str,
    ) -> Option<String> {
        self.script_calls.borrow_mut().push((
            handle.into(),
            src.into(),
            domain.into(),
            path.into(),
            locale.into(),
        ));
        self.script_json
            .borrow()
            .get(&(handle.to_owned(), locale.to_owned()))
            .cloned()
    }
    fn rest_url(&self) -> String {
        "https://site.test/wp-json/".into()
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

// ---- Connected installations -----------------------------------------------------------------------------------

/// The registered members and the grants (the sites route reads nothing else).
#[derive(Default)]
pub struct FakeMembers {
    pub members: RefCell<Vec<Member>>,
    pub grants: RefCell<Vec<Grant>>,
}

impl FakeMembers {
    /// A database member (a network when `network`), connected read-write or read-only.
    pub fn database(&self, id: u64, name: &str, network: bool, access: Access) {
        self.push(
            id,
            name,
            network,
            Connection::Database(DatabaseConnection {
                host: "db.internal".into(),
                database: format!("m{id}"),
                user: "member".into(),
                table_prefix: "wp_".into(),
                charset: None,
                collate: None,
                access,
            }),
        );
    }

    pub fn token(&self, id: u64, name: &str) {
        self.push(
            id,
            name,
            false,
            Connection::Token(TokenConnection {
                admin_api: format!("https://member{id}.test"),
                rest_root: "/wp-json/".into(),
            }),
        );
    }

    fn push(&self, id: u64, name: &str, network: bool, connection: Connection) {
        self.members.borrow_mut().push(Member {
            id: MemberId::new(id).unwrap(),
            installation: InstallationId::parse(&format!("00000000-0000-4000-8000-{id:012}"))
                .unwrap(),
            name: name.into(),
            home: format!("https://member{id}.test/"),
            site_url: format!("https://member{id}.test/"),
            network: network.then(|| NetworkFacts {
                subdomain_install: false,
                domain: format!("member{id}.test"),
                path: "/".into(),
                site_id: 1,
                blog_id: 1,
            }),
            connection,
            revision: 1,
        });
    }

    pub fn grant(&self, user: u64, member: u64, read_only: bool) {
        self.grants.borrow_mut().push(Grant {
            user,
            member: MemberId::new(member).unwrap(),
            role: None,
            local_login: None,
            read_only,
            revision: 1,
        });
    }
}

impl MemberRegistry for FakeMembers {
    fn list(&self) -> Result<Vec<Member>, MembersError> {
        // Deliberately unordered: the route orders by id.
        let mut all = self.members.borrow().clone();
        all.reverse();
        Ok(all)
    }
    fn get(&self, _: MemberId) -> Result<Option<Member>, MembersError> {
        unimplemented!()
    }
    fn add(&self, _: &NewMember) -> Result<MemberId, MembersError> {
        unimplemented!()
    }
    fn update(&self, _: &Member) -> Result<Member, MembersError> {
        unimplemented!()
    }
    fn remove(&self, _: MemberId) -> Result<bool, MembersError> {
        unimplemented!()
    }
    fn is_member(&self, _: u64) -> Result<bool, MembersError> {
        unimplemented!()
    }
}

impl MemberGrants for FakeMembers {
    fn for_user(&self, user: u64) -> Result<Vec<Grant>, MembersError> {
        Ok(self
            .grants
            .borrow()
            .iter()
            .filter(|g| g.user == user)
            .cloned()
            .collect())
    }
    fn for_member(&self, _: MemberId) -> Result<Vec<Grant>, MembersError> {
        unimplemented!()
    }
    fn get(&self, _: u64, _: MemberId) -> Result<Option<Grant>, MembersError> {
        unimplemented!()
    }
    fn put(&self, _: &Grant) -> Result<Grant, MembersError> {
        unimplemented!()
    }
    fn remove(&self, _: u64, _: MemberId) -> Result<bool, MembersError> {
        unimplemented!()
    }
}

impl MemberLinks for FakeMembers {
    fn get(&self, _: u64, _: MemberId) -> Result<Option<i64>, MembersError> {
        unimplemented!()
    }
    fn put(&self, _: &Link) -> Result<(), MembersError> {
        unimplemented!()
    }
    fn remove_member(&self, _: MemberId) -> Result<(), MembersError> {
        unimplemented!()
    }
    fn remove_user(&self, _: u64) -> Result<(), MembersError> {
        unimplemented!()
    }
}

/// The sites route never touches a secret.
impl ConnectionSecrets for FakeMembers {
    fn put(&self, _: &SecretRef, _: &[u8], _: u64) -> Result<(), MembersError> {
        unimplemented!()
    }
    fn reveal(&self, _: &SecretRef) -> Result<Option<Secret>, MembersError> {
        unimplemented!()
    }
    fn delete(&self, _: &SecretRef, _: u64) -> Result<bool, MembersError> {
        unimplemented!()
    }
}

// ---- The world --------------------------------------------------------------------------------------------------

pub struct World {
    pub pages: Rc<MemoryPageRegistry>,
    pub files: Rc<FakeFiles>,
    pub dirs: Option<Rc<FakeDirectories>>,
    pub scripts: Option<Rc<FakeScripts>>,
    pub capabilities: Option<Rc<FakeCapabilities>>,
    pub my_sites: Option<Rc<FakeMySites>>,
    pub members: Option<Rc<FakeMembers>>,
    pub helpers: Rc<FakeHelpers>,
    pub multisite: bool,
    pub blogname: String,
}

impl World {
    pub fn new() -> World {
        World {
            pages: Rc::new(MemoryPageRegistry::new()),
            files: Rc::new(FakeFiles::default()),
            dirs: Some(Rc::new(FakeDirectories::default())),
            scripts: Some(Rc::new(FakeScripts::default())),
            capabilities: Some(Rc::new(FakeCapabilities::default())),
            my_sites: Some(Rc::new(FakeMySites::default())),
            members: Some(Rc::new(FakeMembers::default())),
            helpers: Rc::new(FakeHelpers::default()),
            multisite: false,
            blogname: "My Site".into(),
        }
    }

    pub fn add_file(&self, path: &str, raw: RawTranslations) {
        self.files
            .files
            .borrow_mut()
            .insert(PathBuf::from(path), Ok(raw));
    }

    pub fn add_broken_file(&self, path: &str) {
        self.files
            .files
            .borrow_mut()
            .insert(PathBuf::from(path), Err(ReadError::Invalid("Invalid data")));
    }

    pub fn directory(&self, domain: &str, locale: &str, dir: &str) {
        self.dirs
            .as_ref()
            .expect("bound")
            .dirs
            .borrow_mut()
            .insert((domain.into(), locale.into()), dir.into());
    }

    /// Registers a native page at `path` whose script translations are `scripts`.
    pub fn page(&self, path: &str, scripts: &[&str]) {
        self.pages
            .register(AdminPage {
                path: AdminPath::new(path).unwrap(),
                title: path.into(),
                capability: "read".into(),
                capability_filter: None,
                component: ComponentId::new("acme/page").unwrap(),
                module: Some("acme".into()),
                menu: None,
                menu_current: None,
                text_domains: vec!["acme".into()],
                script_translations: scripts.iter().map(|s| (*s).to_owned()).collect(),
                parts: vec![],
                data: PageData::None,
                writes: vec![],
                legacy_queries: vec![],
                screen_setup: None,
                screen_scripts: None,
                screen_render: None,
            })
            .unwrap();
    }

    pub fn ports(&self) -> ShellPorts {
        ShellPorts {
            identity: Rc::new(NoCapabilities),
            pages: self.pages.clone(),
            routes: Rc::new(MemoryRouteRegistry::new()),
            menu: Rc::new(Unused),
            options: Rc::new(FakeOptions(self.blogname.clone())),
            meta: Rc::new(crate::meta_support::UnusedMeta),
            users: None,
            profiles: None,
            capabilities: self.capabilities.clone().map(|c| c as Rc<dyn Capabilities>),
            user_sites: Some(Rc::new(FakeUserSites(1))),
            auth: None,
            tokens: None,
            changes: None,
            nonces: None,
            sites: self.my_sites.clone().map(|s| s as Rc<dyn MySites>),
            text_domains: self
                .dirs
                .clone()
                .map(|d| d as Rc<dyn TextDomainDirectories>),
            translation_files: self.files.clone(),
            screens: None,
            scripts: self.scripts.clone().map(|s| s as Rc<dyn Dependencies>),
            styles: None,
            modules: None,
            classic: Rc::new(Unused),
            classic_admin: Rc::new(Unused),
            cookies: Rc::new(Unused),
            helpers: self.helpers.clone(),
            hooks: Rc::new(Unused),
            multisite: self.multisite,
            runtime_version: "0.0.0-test",
            database: Rc::new(Unused),
            members: self.members.clone().map(|m| MembersStore {
                registry: m.clone(),
                grants: m.clone(),
                links: m.clone(),
                secrets: m,
            }),
        }
    }

    /// `GET` the plain route `name` with `query` and `headers`, as `user`.
    pub fn get(
        self: &Rc<Self>,
        name: &str,
        user: Option<u64>,
        query: &[(&str, Value)],
        headers: &[(&str, &str)],
    ) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        let world = self.clone();
        shell_registrar(Rc::new(move || world.ports()))(self.pages.as_ref(), &routes);
        let route: AdminRoute = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .expect("the route");
        assert_eq!(route.methods, vec![RestMethod::Get]);
        assert!(route.hooks.is_empty(), "a plain route fires no hook");
        let RouteHandler::Plain(handler) = &route.handler else {
            panic!("a plain route");
        };
        let call = AdminCall {
            route: RouteName::new(name).unwrap(),
            method: RestMethod::Get,
            path_params: BTreeMap::new(),
            query: query
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
            body: Value::Map(Default::default()),
            user,
            headers: headers
                .iter()
                .map(|(k, v)| {
                    (
                        k.to_ascii_lowercase().replace('-', "_"),
                        vec![(*v).to_owned()],
                    )
                })
                .collect(),
            raw_body: Vec::new(),
        };
        match handler.handle(&call) {
            Ok(reply) => reply,
            Err(AdminError::Handler {
                code,
                message,
                status,
            }) => AdminReply {
                status,
                body: Value::map([
                    ("code", Value::from(code)),
                    ("message", Value::from(message)),
                ]),
                headers: Vec::new(),
            },
            Err(other) => panic!("{other:?}"),
        }
    }
}

pub fn s(text: &str) -> Value {
    Value::from(text)
}

pub fn json(value: &Value) -> serde_json::Value {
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

/// The keys of a map, in order.
pub fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

pub fn header<'a>(reply: &'a AdminReply, name: &str) -> Option<&'a str> {
    reply
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}
