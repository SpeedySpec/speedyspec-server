//! A member worker inside a connected network: the blog the front names in `SPEEDYSPEC_MEMBER_BLOG` is entered through
//! `MySites::switch_to` once the assertion's user is known, and only when that user is on the blog (or a super admin)
//! and the hub signed the assertion for it; it is restored as the request ends, whatever happened in between. `My
//! Sites` in the network lists each blog's `adminRoot` under the front's `SPEEDYSPEC_MEMBER_ROOT`. The worker is
//! read-only for its routes while its connection or the assertion is.
//!
//! WordPress's users and meta are small PHP stand-ins over `$GLOBALS`, the REST server is a stand-in that runs
//! `rest_pre_dispatch` then a route, and `MySites` is a fake that records what it was asked. Each member request is the
//! area's `request_start`, the dispatch, then `request_end`. PHP boots once per process, so this file has its own
//! `main()` (`harness = false`).

use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin_contracts::{AdminCall, RouteHandler};
use speedyspec_admin_members::{GRANT_APPLIED_META, HmacAssertionSigner, LINK_META, link_mark};
use speedyspec_admin_members_contracts::{
    AssertedAccess, AssertionClaims, AssertionSigner, EffectiveRole, InstallationId, MemberId,
};
use speedyspec_admin_php::{
    AdminArea, AdminHosting, INSTALLATION_ID_ENV, MembersServices, PhpDatabaseHealth, PhpMetadata,
    PhpOptions,
};
use speedyspec_admin_rest::{APP_ROLE_ENV, MEMBER_ROLE};
use speedyspec_container::{Container, Lifetime};
use speedyspec_front_wire::{
    ADMIN_BASE_PARAM, ASSERTION_PARAM, HUB_INSTALLATION_ID_ENV, HUB_REST_ORIGIN_PARAM,
    MEMBER_ACCESS_ENV, MEMBER_ASSERTION_KEY_ENV, MEMBER_BLOG_PARAM, MEMBER_ROOT_PARAM,
};
use speedyspec_hooks::Value;
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_jws::member_assertion_secret;
use speedyspec_operation_contracts::{Identity, Value as OpValue};
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_serialize::PhpValue;
use speedyspec_secrets::CurrentScope;
use speedyspec_secrets_contracts::SecretsError;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_i18n_contracts::{RawTranslations, ReadError, TranslationFileReader};
use speedyspec_wp_sites_contracts::{MySites, UserSite, keys::MY_SITES};
use speedyspec_wp_users_contracts::{USER_WRITES, UserError, UserId, UserWriteResult, UserWrites};

const HUB: &str = "00000000-0000-4000-8000-0000000000aa";
const MEMBER: &str = "00000000-0000-4000-8000-000000000001";
const FRONT_KEY: [u8; 32] = [0x5a; 32];
/// The hub user every assertion names.
const HUB_USER: u64 = 7;
/// The local user hub user 7 is linked to: on blogs 1 and 3.
const LOCAL_USER: i64 = 1;
/// A local user on blog 1 only.
const OTHER_USER: i64 = 2;
/// The member's id at the hub.
const SITE: u64 = 12;
/// What the front sends for `…/sites/12/sites/3/…` (a path route).
const ROOT_OF_BLOG_3: &str = "/wp-json/ss-admin-api/v1/sites/12/sites/3/";

/// WordPress's user meta, roles and the REST server, as the member's adapter and guards call them.
const WORDPRESS: &str = r#"
if (!class_exists('WP_Error')) {
    class WP_Error {
        public function __construct(public $code = '', public $message = '', public $data = '') {}
    }
}
function __($text, $domain = 'default') { return $text; }
function is_multisite() { return true; }
function is_ssl() { return 'on' === ($_SERVER['HTTPS'] ?? ''); }
if (!defined('BLOG_ID_CURRENT_SITE')) { define('BLOG_ID_CURRENT_SITE', 1); }
$GLOBALS['test_users'] = [];
$GLOBALS['super_admins'] = [];
function test_seed($id, $meta) { $GLOBALS['test_users'][$id] = ['role' => 'administrator', 'meta' => $meta]; }
function get_user_meta($id, $key = '', $single = false) {
    $v = $GLOBALS['test_users'][(int) $id]['meta'][$key] ?? null;
    return $single ? ($v ?? '') : (null === $v ? [] : [$v]);
}
function update_user_meta($id, $key, $value) { $GLOBALS['test_users'][(int) $id]['meta'][$key] = (string) $value; return true; }
function delete_user_meta($id, $key, $value = '') { unset($GLOBALS['test_users'][(int) $id]['meta'][$key]); return true; }
function get_users($args) {
    $ids = [];
    foreach ($GLOBALS['test_users'] as $id => $u) {
        if (($u['meta'][$args['meta_key']] ?? null) === $args['meta_value']) { $ids[] = (string) $id; }
    }
    sort($ids);
    return array_slice($ids, 0, $args['number'] ?? count($ids));
}
function get_role($role) { return in_array($role, ['administrator', 'editor'], true) ? (object) ['name' => $role] : null; }
function is_super_admin($id = false) { return in_array((int) $id, $GLOBALS['super_admins'], true); }
function grant_super_admin($id) { $GLOBALS['super_admins'][] = (int) $id; return true; }
function revoke_super_admin($id) { $GLOBALS['super_admins'] = array_values(array_diff($GLOBALS['super_admins'], [(int) $id])); return true; }
function test_update_user($d) { $GLOBALS['test_users'][(int) $d['ID']]['role'] = $d['role'] ?? 'administrator'; return (int) $d['ID']; }
class Test_REST_Request {
    public function __construct(public $method, public $route) {}
    public function get_method() { return $this->method; }
    public function get_route() { return $this->route; }
}
if (!class_exists('WP_REST_Server')) {
    class WP_REST_Server {
        protected $dispatching_requests = [];
        public function dispatch($request) {
            $this->dispatching_requests[] = $request;
            try {
                $result = apply_filters('rest_pre_dispatch', null, $this, $request);
                if (!empty($result)) { return $result; }
                if ('/ss-admin-api/v1/fails' === $request->get_route()) { throw new RuntimeException('the handler failed'); }
                $GLOBALS['handled'][] = $request->get_route();
                return ['served' => $request->get_route()];
            } finally {
                array_pop($this->dispatching_requests);
            }
        }
    }
}
/// `method route` through the REST server, as the member serves it.
function member_dispatch($method, $route) {
    $GLOBALS['handled'] = [];
    apply_filters('determine_current_user', false);
    $errors = apply_filters('rest_authentication_errors', null);
    if ($errors instanceof WP_Error) {
        return json_encode(['code' => $errors->code, 'status' => $errors->data['status'] ?? null]);
    }
    $answer = (new WP_REST_Server())->dispatch(new Test_REST_Request($method, $route));
    if ($answer instanceof WP_Error) {
        $answer = ['code' => $answer->code, 'status' => $answer->data['status'] ?? null, 'area' => $answer->data['area'] ?? null];
    }
    return json_encode(['answer' => $answer, 'handled' => $GLOBALS['handled']]);
}
"#;

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn id(text: &str) -> InstallationId {
    InstallationId::parse(text).unwrap()
}

fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// The assertion the hub signs for hub user 7, linked to local user `local`, for `blog` of the network.
fn assertion(blog: Option<u64>, access: AssertedAccess) -> String {
    let issued = now();
    HmacAssertionSigner::new(&FRONT_KEY, id(HUB))
        .sign(&AssertionClaims {
            hub: id(HUB),
            audience: id(MEMBER),
            hub_user: HUB_USER,
            member: MemberId::new(SITE).unwrap(),
            blog,
            local_user: Some(LOCAL_USER),
            link: None,
            role: EffectiveRole::Role("administrator".into()),
            access,
            grant_revision: 1,
            admin_base: None,
            issued,
            expires: issued + 30,
            id: "j".into(),
        })
        .unwrap()
}

/// The network's blogs: 1 (the main blog), 3 and 4. Local user 1 is on 1 and 3, local user 2 on 1 only.
struct NetworkSites {
    log: Rc<RefCell<Vec<String>>>,
}

impl MySites for NetworkSites {
    fn blogs_of_user(&self, user: UserId) -> Vec<UserSite> {
        let ids: &[u64] = match user.0 {
            LOCAL_USER => &[1, 3],
            OTHER_USER => &[1],
            _ => &[],
        };
        ids.iter().filter_map(|id| self.site(*id)).collect()
    }

    fn site(&self, id: u64) -> Option<UserSite> {
        [1, 3, 4].contains(&id).then(|| UserSite {
            id,
            name: format!("Blog {id}"),
        })
    }

    fn home_url(&self, id: u64) -> String {
        format!("https://net.example/{id}/")
    }

    fn rest_url(&self, id: u64) -> String {
        format!("https://net.example/{id}/wp-json/")
    }

    fn switch_to(&self, id: u64) {
        self.log.borrow_mut().push(format!("switch_to({id})"));
    }

    fn restore(&self) {
        self.log.borrow_mut().push("restore()".into());
    }
}

/// `update_user` over the PHP stand-in; the member only sets roles here.
struct FakeWrites;

impl UserWrites for FakeWrites {
    fn insert_user(&self, _: &PhpValue) -> Result<UserWriteResult, UserError> {
        unimplemented!("the user is linked")
    }
    fn update_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        let PhpValue::Array(items) = userdata else {
            return Err(UserError::Hook("userdata".into()));
        };
        let id = items
            .iter()
            .find_map(|(_, v)| match v {
                PhpValue::Int(id) => Some(*id),
                _ => None,
            })
            .unwrap_or(0);
        speedyspec_php::call(
            &Value::Str("test_update_user".into()),
            &[Value::Array(vec![(
                speedyspec_hooks::Key::Str("ID".into()),
                Value::Int(id),
            )])],
        )
        .map_err(|e| UserError::Hook(e.to_string()))?;
        Ok(Ok(id))
    }
    fn username_exists(&self, _: &PhpValue) -> Result<Value, UserError> {
        Ok(Value::Bool(false))
    }
    fn create_user(
        &self,
        _: &PhpValue,
        _: &PhpValue,
        _: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        unimplemented!()
    }
    fn delete_user(&self, _: &PhpValue, _: &PhpValue) -> Result<bool, UserError> {
        unimplemented!()
    }
    fn editable_roles(&self) -> Result<Value, UserError> {
        unimplemented!()
    }
    fn email_exists(&self, _: &PhpValue) -> Result<Value, UserError> {
        unimplemented!()
    }
    fn validate_username(&self, _: &PhpValue) -> Result<Value, UserError> {
        unimplemented!()
    }
    fn register_new_user(&self, _: &PhpValue, _: &PhpValue) -> Result<Value, UserError> {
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

/// A member worker never stores or reveals connection secrets.
struct NoSecrets;

impl speedyspec_admin_members_contracts::ConnectionSecrets for NoSecrets {
    fn put(
        &self,
        _: &speedyspec_admin_members_contracts::SecretRef,
        _: &[u8],
        _: u64,
    ) -> Result<(), speedyspec_admin_members_contracts::MembersError> {
        Err(speedyspec_admin_members_contracts::MembersError::Secrets(
            "none",
        ))
    }
    fn reveal(
        &self,
        _: &speedyspec_admin_members_contracts::SecretRef,
    ) -> Result<
        Option<speedyspec_secrets_contracts::Secret>,
        speedyspec_admin_members_contracts::MembersError,
    > {
        Err(speedyspec_admin_members_contracts::MembersError::Secrets(
            "none",
        ))
    }
    fn delete(
        &self,
        _: &speedyspec_admin_members_contracts::SecretRef,
        _: u64,
    ) -> Result<bool, speedyspec_admin_members_contracts::MembersError> {
        Err(speedyspec_admin_members_contracts::MembersError::Secrets(
            "none",
        ))
    }
}

struct SingleSite;

impl CurrentScope for SingleSite {
    fn current(&self) -> Result<(u64, u64), SecretsError> {
        Ok((1, 1))
    }
    fn is_multisite(&self) -> Result<bool, SecretsError> {
        Ok(true)
    }
}

struct Everyone;

impl Identity for Everyone {
    fn can(&self, _: Option<u64>, _: &str, _: &[OpValue]) -> bool {
        true
    }
}

struct NoTranslations;

impl TranslationFileReader for NoTranslations {
    fn read(&self, _: &std::path::Path) -> Result<RawTranslations, ReadError> {
        Err(ReadError::Unreadable)
    }
}

/// The member worker under test.
struct Member {
    php: Php,
    area: AdminArea,
    container: Rc<Container>,
    log: Rc<RefCell<Vec<String>>>,
}

/// One member request: its assertion and params, with `MySites` bound when `sites`.
struct Request {
    assertion: Option<String>,
    params: Vec<(&'static str, String)>,
    sites: bool,
}

impl Request {
    /// A request for `blog` (`SPEEDYSPEC_MEMBER_BLOG`, and the assertion's `blg`), read-write.
    fn blog(blog: Option<u64>) -> Self {
        let mut params = vec![
            ("HTTP_HOST", "hub.example".to_string()),
            ("HTTPS", "on".to_string()),
            // The static admin, hosted apart from the hub: never adminRoot's origin.
            (ADMIN_BASE_PARAM, "https://admin.example/app/".to_string()),
            // The hub's REST origin, stamped on the admit decision and passed by the front: adminRoot's origin.
            (HUB_REST_ORIGIN_PARAM, "https://hub.example".to_string()),
        ];
        match blog {
            Some(blog) => {
                params.push((MEMBER_BLOG_PARAM, blog.to_string()));
                params.push((
                    MEMBER_ROOT_PARAM,
                    format!("/wp-json/ss-admin-api/v1/sites/{SITE}/sites/{blog}/"),
                ));
            }
            None => params.push((
                MEMBER_ROOT_PARAM,
                format!("/wp-json/ss-admin-api/v1/sites/{SITE}/"),
            )),
        }
        Request {
            assertion: Some(assertion(blog, AssertedAccess::ReadWrite)),
            params,
            sites: true,
        }
    }
}

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

impl Member {
    /// A fresh PHP request with the stand-ins and the two local users, local user 1 linked to hub user 7.
    fn reset(&self) -> Result<(), String> {
        self.php.restart_request().map_err(|e| e.to_string())?;
        run(&self.php, WORDPRESS)?;
        let mark = link_mark(&id(HUB), HUB_USER);
        // The grant already applied, so signing in changes nothing.
        let applied = format!(r#"{{"grv":1,"role":"administrator","iat":{}}}"#, now() - 60);
        run(
            &self.php,
            &format!(
                "test_seed({LOCAL_USER}, [{} => {}, {} => {}]); test_seed({OTHER_USER}, []);",
                quote(LINK_META),
                quote(&mark),
                quote(GRANT_APPLIED_META),
                quote(&applied),
            ),
        )?;
        self.log.borrow_mut().clear();
        Ok(())
    }

    /// `request` through the area's request start, `during` (its answer or how it failed), and the request end.
    fn send<T>(
        &self,
        request: &Request,
        during: impl FnOnce(&Member) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut clear = String::from("header_remove();");
        for name in [
            ASSERTION_PARAM,
            MEMBER_BLOG_PARAM,
            MEMBER_ROOT_PARAM,
            ADMIN_BASE_PARAM,
            HUB_REST_ORIGIN_PARAM,
            "HTTP_HOST",
            "HTTPS",
        ] {
            clear.push_str(&format!("unset($_SERVER['{name}']);"));
        }
        run(&self.php, &clear)?;
        if let Some(assertion) = &request.assertion {
            run(
                &self.php,
                &format!("$_SERVER['{ASSERTION_PARAM}'] = {};", quote(assertion)),
            )?;
        }
        for (name, value) in &request.params {
            run(
                &self.php,
                &format!("$_SERVER['{name}'] = {};", quote(value)),
            )?;
        }
        let scope = self.container.registering(Lifetime::Request);
        self.container
            .bind_port::<dyn UserWrites>(USER_WRITES, |_, _| Ok(Rc::new(FakeWrites)));
        if request.sites {
            let sites: Rc<dyn MySites> = Rc::new(NetworkSites {
                log: self.log.clone(),
            });
            self.container
                .bind_port::<dyn MySites>(MY_SITES, move |_, _| Ok(sites.clone()));
        }
        drop(scope);
        self.area.request_start();
        let out = during(self);
        self.area.request_end();
        self.container.end_request();
        out
    }

    /// `method route` dispatched as the member serves it: the answer, or how dispatching failed.
    fn dispatch(&self, method: &str, route: &str) -> Result<serde_json::Value, String> {
        match run(
            &self.php,
            &format!(
                "return member_dispatch({}, {});",
                quote(method),
                quote(route)
            ),
        )? {
            Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}")),
            other => Err(format!("the dispatch answered {other:?}")),
        }
    }

    fn log(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// The dispatch answered 403 `ss_admin_site_forbidden` and no handler ran.
fn forbidden(got: &serde_json::Value) -> Result<(), String> {
    check(
        got["answer"]["code"] == "ss_admin_site_forbidden"
            && got["answer"]["status"] == 403
            && got["handled"] == serde_json::json!([]),
        || format!("not 403 ss_admin_site_forbidden: {got}"),
    )
}

fn case_blog_switched_and_restored(member: &Member) -> Result<(), String> {
    member.reset()?;
    let got = member.send(&Request::blog(Some(3)), |m| {
        let got = m.dispatch("GET", "/ss-admin-api/v1/router")?;
        // Entered while the request runs, once (a second dispatch finds it entered).
        let during = m.log();
        let again = m.dispatch("GET", "/ss-admin-api/v1/router")?;
        Ok((got, during, again))
    })?;
    let (got, during, again) = got;
    check(
        got["answer"]["served"] == "/ss-admin-api/v1/router"
            && again["answer"]["served"] == "/ss-admin-api/v1/router",
        || format!("not served: {got} {again}"),
    )?;
    check(during == ["switch_to(3)"], || {
        format!("not entered while running: {during:?}")
    })?;
    check(member.log() == ["switch_to(3)", "restore()"], || {
        format!("not restored: {:?}", member.log())
    })
}

fn case_restored_when_the_handler_fails(member: &Member) -> Result<(), String> {
    member.reset()?;
    let failed = member.send(&Request::blog(Some(3)), |m| {
        m.dispatch("GET", "/ss-admin-api/v1/fails")
    });
    check(failed.is_err(), || {
        format!("the handler did not fail: {failed:?}")
    })?;
    check(member.log() == ["switch_to(3)", "restore()"], || {
        format!("not restored after the failure: {:?}", member.log())
    })?;
    // The next request starts on the main blog, entering nothing.
    member.log.borrow_mut().clear();
    let got = member.send(&Request::blog(None), |m| {
        m.dispatch("GET", "/ss-admin-api/v1/router")
    })?;
    check(got["answer"]["served"] == "/ss-admin-api/v1/router", || {
        format!("{got}")
    })?;
    check(member.log().is_empty(), || format!("{:?}", member.log()))
}

fn case_a_user_not_on_the_blog_is_forbidden(member: &Member) -> Result<(), String> {
    member.reset()?;
    // Local user 1 is linked to hub user 7; relink hub user 7 to local user 2, who is on blog 1 only.
    let mark = link_mark(&id(HUB), HUB_USER);
    let applied = format!(r#"{{"grv":1,"role":"administrator","iat":{}}}"#, now() - 60);
    run(
        &member.php,
        &format!(
            "test_seed({LOCAL_USER}, []); test_seed({OTHER_USER}, [{} => {}, {} => {}]);",
            quote(LINK_META),
            quote(&mark),
            quote(GRANT_APPLIED_META),
            quote(&applied),
        ),
    )?;
    let got = member.send(&Request::blog(Some(3)), |m| {
        m.dispatch("POST", "/ss-admin-api/v1/settings/general")
    })?;
    forbidden(&got)?;
    check(member.log().is_empty(), || {
        format!("entered anyway: {:?}", member.log())
    })?;
    // A super admin enters any blog of the network that exists, and no other.
    run(
        &member.php,
        &format!("$GLOBALS['super_admins'] = [{OTHER_USER}];"),
    )?;
    let got = member.send(&Request::blog(Some(3)), |m| {
        m.dispatch("GET", "/ss-admin-api/v1/router")
    })?;
    check(got["answer"]["served"] == "/ss-admin-api/v1/router", || {
        format!("a super admin was refused: {got}")
    })?;
    member.log.borrow_mut().clear();
    let got = member.send(&Request::blog(Some(9)), |m| {
        m.dispatch("GET", "/ss-admin-api/v1/router")
    })?;
    forbidden(&got)?;
    check(member.log().is_empty(), || format!("{:?}", member.log()))
}

fn case_the_assertion_must_name_the_blog(member: &Member) -> Result<(), String> {
    member.reset()?;
    // Signed for blog 4, sent for blog 3.
    let mut request = Request::blog(Some(3));
    request.assertion = Some(assertion(Some(4), AssertedAccess::ReadWrite));
    forbidden(&member.send(&request, |m| m.dispatch("GET", "/ss-admin-api/v1/router"))?)?;
    // Signed for blog 3, sent for the main blog.
    let mut request = Request::blog(None);
    request.assertion = Some(assertion(Some(3), AssertedAccess::ReadWrite));
    forbidden(&member.send(&request, |m| m.dispatch("GET", "/ss-admin-api/v1/router"))?)?;
    // A malformed blog, whatever the assertion says.
    for bad in ["03", "0", "3a", "18446744073709551616"] {
        let mut request = Request::blog(Some(3));
        request
            .params
            .retain(|(name, _)| *name != MEMBER_BLOG_PARAM);
        request.params.push((MEMBER_BLOG_PARAM, bad.to_string()));
        forbidden(&member.send(&request, |m| m.dispatch("GET", "/ss-admin-api/v1/router"))?)?;
    }
    check(member.log().is_empty(), || {
        format!("entered anyway: {:?}", member.log())
    })
}

fn case_sites_unbound_is_unavailable(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut request = Request::blog(Some(3));
    request.sites = false;
    let got = member.send(&request, |m| m.dispatch("GET", "/ss-admin-api/v1/router"))?;
    check(
        got["answer"]["code"] == "ss_admin_unavailable"
            && got["answer"]["status"] == 501
            && got["answer"]["area"] == "sites"
            && got["handled"] == serde_json::json!([]),
        || format!("not 501 sites: {got}"),
    )
}

/// What [`admin_roots`] lists for an entry without `adminRoot`.
const ABSENT: &str = "<absent>";

/// Each blog's `adminRoot` in `My Sites`, answering `request`.
fn admin_roots(member: &Member, request: &Request) -> Result<Vec<(i64, String)>, String> {
    let reply = member.send(request, |m| {
        m.dispatch("GET", "/ss-admin-api/v1/sites")?;
        let routes = m.area.routes();
        let sites = routes
            .routes()
            .into_iter()
            .find(|route| route.name.as_str() == "ss-admin-api/sites")
            .ok_or("no sites route")?;
        let RouteHandler::Plain(handler) = &sites.handler else {
            return Err("the sites route is not plain".into());
        };
        handler
            .handle(&AdminCall {
                route: sites.name.clone(),
                method: speedyspec_rest_contracts::RestMethod::Get,
                path_params: Default::default(),
                query: Default::default(),
                body: OpValue::Null,
                user: Some(LOCAL_USER as u64),
                headers: Default::default(),
                raw_body: Vec::new(),
            })
            .map_err(|e| format!("{e:?}"))
    })?;
    let OpValue::List(listed) = &reply.body else {
        return Err(format!("not a list: {:?}", reply.body));
    };
    let roots: Vec<(i64, String)> = listed
        .iter()
        .map(|site| {
            let id = match site.get("id") {
                Some(OpValue::Int(id)) => *id,
                _ => 0,
            };
            let root = match site.get("adminRoot") {
                Some(OpValue::String(root)) => root.clone(),
                Some(other) => format!("{other:?}"),
                None => ABSENT.into(),
            };
            (id, root)
        })
        .collect();
    Ok(roots)
}

fn case_my_sites_lists_admin_roots_under_the_member_root(member: &Member) -> Result<(), String> {
    member.reset()?;
    let roots = admin_roots(member, &Request::blog(Some(3)))?;
    check(
        roots
            == [
                (
                    1,
                    format!("https://hub.example/wp-json/ss-admin-api/v1/sites/{SITE}/"),
                ),
                (
                    3,
                    format!("https://hub.example/wp-json/ss-admin-api/v1/sites/{SITE}/sites/3/"),
                ),
            ],
        || format!("adminRoot: {roots:?}"),
    )?;
    check(
        roots[1].1 == format!("https://hub.example{ROOT_OF_BLOG_3}"),
        || format!("{roots:?}"),
    )?;
    // The client's Host header changes nothing: the origin is the hub's REST origin.
    let mut hostile = Request::blog(Some(3));
    for (name, value) in &mut hostile.params {
        if *name == "HTTP_HOST" {
            *value = "evil.example".into();
        }
    }
    let from_hostile = admin_roots(member, &hostile)?;
    check(from_hostile == roots, || {
        format!("Host header reflected: {from_hostile:?}")
    })?;
    // Without the hub's REST origin the network's blogs have no adminRoot, and the worker says so once.
    let log = std::env::temp_dir().join(format!("ss-member-blog-{}.log", std::process::id()));
    let _ = std::fs::remove_file(&log);
    run(
        &member.php,
        &format!(
            "ini_set('error_log', {});",
            quote(&log.display().to_string())
        ),
    )?;
    let mut unrooted = Request::blog(Some(3));
    unrooted
        .params
        .retain(|(name, _)| *name != HUB_REST_ORIGIN_PARAM);
    let from_unrooted = admin_roots(member, &unrooted)?;
    run(&member.php, "ini_restore('error_log');")?;
    let logged = std::fs::read_to_string(&log).unwrap_or_default();
    let _ = std::fs::remove_file(&log);
    check(
        from_unrooted == [(1, ABSENT.to_string()), (3, ABSENT.to_string())],
        || format!("{from_unrooted:?}"),
    )?;
    check(
        logged
            .matches("ss-admin-api: the hub's REST origin is missing")
            .count()
            == 1,
        || format!("log: {logged:?}"),
    )
}

fn case_read_only_routes_follow_the_assertion(member: &Member) -> Result<(), String> {
    member.reset()?;
    let read_only = member.area.read_only_when();
    let mut request = Request::blog(None);
    let writes = member.send(&request, |_| Ok(read_only()))?;
    check(!writes, || "a read-write assertion was read-only".into())?;
    request.assertion = Some(assertion(None, AssertedAccess::ReadOnly));
    let reads = member.send(&request, |_| Ok(read_only()))?;
    check(reads, || "a read-only assertion could write".into())?;
    request.assertion = None;
    let nobody = member.send(&request, |_| Ok(read_only()))?;
    check(nobody, || "a request with no assertion could write".into())
}

type Case = fn(&Member) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    (
        "the_blog_is_entered_once_and_restored",
        case_blog_switched_and_restored,
    ),
    (
        "the_blog_is_restored_when_the_handler_fails",
        case_restored_when_the_handler_fails,
    ),
    (
        "a_user_not_on_the_blog_is_forbidden",
        case_a_user_not_on_the_blog_is_forbidden,
    ),
    (
        "the_assertion_must_name_the_blog",
        case_the_assertion_must_name_the_blog,
    ),
    (
        "sites_unbound_is_unavailable",
        case_sites_unbound_is_unavailable,
    ),
    (
        "my_sites_lists_admin_roots_under_the_member_root",
        case_my_sites_lists_admin_roots_under_the_member_root,
    ),
    (
        "read_only_routes_follow_the_assertion",
        case_read_only_routes_follow_the_assertion,
    ),
];

fn member_env() -> Vec<(String, String)> {
    [
        (APP_ROLE_ENV, MEMBER_ROLE.to_string()),
        (INSTALLATION_ID_ENV, MEMBER.to_string()),
        (HUB_INSTALLATION_ID_ENV, HUB.to_string()),
        (
            MEMBER_ASSERTION_KEY_ENV,
            hex(member_assertion_secret(&FRONT_KEY, MEMBER).as_slice()),
        ),
        (MEMBER_ACCESS_ENV, "read-write".to_string()),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v))
    .collect()
}

fn main() -> ExitCode {
    let container = Rc::new(Container::new());
    let hooks = WpHooksArea::new(container.clone(), Rc::new(MemoryHookStore::new()));
    let area = AdminArea::new(container.clone(), Rc::new(|_| Value::Null));
    let env = member_env();
    let hosting = match AdminHosting::from_env(&env) {
        Ok(hosting) => hosting.with_member_admin_base(),
        Err(err) => {
            println!("FAILED: hosting: {err}");
            return ExitCode::FAILURE;
        }
    };
    area.set_hosting(hosting);
    let services = MembersServices {
        database: None,
        secrets: Rc::new(NoSecrets),
        multisite: Rc::new(|| SingleSite.is_multisite()),
    };
    if let Err(err) = area.serve_members(&env, services) {
        println!("FAILED: serve_members: {err}");
        return ExitCode::FAILURE;
    }
    let ports: speedyspec_admin_shell::PortsFactory = {
        let area = area.clone();
        Rc::new(move || {
            area.shell_ports(
                Rc::new(Everyone),
                Rc::new(PhpOptions),
                Rc::new(PhpMetadata),
                Rc::new(NoTranslations),
                Rc::new(PhpDatabaseHealth),
                "test",
            )
        })
    };
    area.add_registrar(speedyspec_admin_shell::shell_registrar(ports));
    let areas: Vec<Rc<dyn NativeArea>> = vec![Rc::new(hooks), Rc::new(area.clone())];
    let php = match Php::boot(BootOptions {
        hooks: Rc::new(MemoryHooks::new()),
        preload: &[],
        areas,
        strip_native_under: Vec::new(),
    }) {
        Ok(php) => php,
        Err(err) => {
            println!("FAILED: boot: {err}");
            return ExitCode::FAILURE;
        }
    };
    let member = Member {
        php,
        area,
        container,
        log: Rc::new(RefCell::new(Vec::new())),
    };
    let mut failed = 0;
    for (name, case) in CASES {
        match case(&member) {
            Ok(()) => println!("ok: {name}"),
            Err(why) => {
                failed += 1;
                println!("FAILED: {name}: {why}");
            }
        }
    }
    if failed == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
