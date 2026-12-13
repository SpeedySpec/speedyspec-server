//! A member worker (`SPEEDYSPEC_APP_ROLE=admin-api-member`) trusts only the front's assertion: no assertion, a bad
//! one, a cookie or a bearer the hub would accept are 401 `ss_admin_invalid_assertion`; a verified one makes the hub
//! user's linked local user current, linking a named one or creating one (never taking over a local user of the same
//! login), mirrors the hub's current grant (once per grant revision and role, never from an older assertion; super
//! admin revoked only where the hub granted it), and names a new link in `X-SS-Member-Link`. Only the admin API is
//! served: a `rest_route` outside `ss-admin-api/v1` (a form body's too) or none is 404 before the front end runs, a
//! matched route outside it is 404, and a read-only grant's write is 403. The admin base is the front's
//! `SPEEDYSPEC_ADMIN_BASE`, never the client's `X-SS-Admin-Base`.
//!
//! WordPress's users, meta, roles and super admins are small PHP stand-ins over `$GLOBALS`; the users area's
//! `UserWrites` is a fake that calls them. Each case runs in one PHP request, and each of its member requests is the
//! area's `request_start`, the filters WordPress applies, then `request_end`. PHP boots once per process, so this
//! file has its own `main()` (`harness = false`).

use std::process::ExitCode;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin_members::{
    HmacAssertionSigner, READ_ONLY_SESSION, ReadOnlySession, ScopedAssertionSigner,
};
use speedyspec_admin_members_contracts::{
    AssertedAccess, AssertionClaims, EffectiveRole, InstallationId, LinkRequest, MemberId,
};
use speedyspec_admin_php::{
    AdminArea, AdminHosting, INSTALLATION_ID_ENV, MembersServices, request_token_scopes,
};
use speedyspec_admin_rest::{APP_ROLE_ENV, MEMBER_ROLE};
use speedyspec_container::{Container, Lifetime};
use speedyspec_front_wire::{
    ADMIN_BASE_PARAM, ASSERTION_PARAM, HUB_INSTALLATION_ID_ENV, MEMBER_ACCESS_ENV,
    MEMBER_ASSERTION_KEY_ENV, MEMBER_LINK_HEADER,
};
use speedyspec_hooks::{Key, Value};
use speedyspec_hooks_memory::MemoryHooks;
use speedyspec_jws::member_assertion_secret;
use speedyspec_php::{BootOptions, NativeArea, Php};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_secrets::CurrentScope;
use speedyspec_secrets_contracts::SecretsError;
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_hooks_php::WpHooksArea;
use speedyspec_wp_tokens_contracts::{BlogScope, TokenAccess, TokenScope};
use speedyspec_wp_users_contracts::{
    SESSION_TOKENS, SessionClaims, SessionMethod, SessionTokens, SignedIn, TokenIssueError,
    TokenRejected, USER_WRITES, UserError, UserId, UserWriteError, UserWriteResult, UserWrites,
};

const HUB: &str = "00000000-0000-4000-8000-0000000000aa";
const MEMBER: &str = "00000000-0000-4000-8000-000000000001";
const OTHER_MEMBER: &str = "00000000-0000-4000-8000-000000000002";
const OTHER_HUB: &str = "00000000-0000-4000-8000-0000000000bb";
/// The front's key; the member gets only its own secret derived from it.
const FRONT_KEY: [u8; 32] = [0x5a; 32];
/// A session token the hub's bearer authenticator would accept.
const HUB_BEARER: &str = "header.payload.signature";

/// WordPress's user functions over `$GLOBALS`, as the member's adapter calls them.
const WORDPRESS: &str = r#"
if (!class_exists('WP_Error')) {
    class WP_Error {
        public function __construct(public $code = '', public $message = '', public $data = '') {}
    }
}
function __($text, $domain = 'default') { return $text; }
function is_multisite() { return !empty($GLOBALS['multisite']); }
$GLOBALS['test_users'] = [];
$GLOBALS['role_writes'] = [];
$GLOBALS['super_admins'] = [];
$GLOBALS['inserted'] = [];
function test_seed($id, $login, $email) {
    $GLOBALS['test_users'][$id] = ['login' => $login, 'email' => $email, 'role' => 'subscriber', 'meta' => []];
}
function test_username_exists($login) {
    foreach ($GLOBALS['test_users'] as $id => $u) { if ($u['login'] === $login) { return $id; } }
    return false;
}
function test_insert_user($d) {
    foreach ($GLOBALS['test_users'] as $u) { if ($u['email'] === $d['user_email']) { return 'existing_user_email'; } }
    $id = max(array_merge([0], array_keys($GLOBALS['test_users']))) + 1;
    $GLOBALS['test_users'][$id] = ['login' => $d['user_login'], 'email' => $d['user_email'], 'role' => 'subscriber', 'meta' => [], 'display_name' => $d['display_name'] ?? ''];
    $GLOBALS['inserted'][] = ['keys' => array_keys($d), 'pass_length' => strlen($d['user_pass'] ?? '')];
    return $id;
}
function test_update_user($d) {
    $id = (int) $d['ID'];
    if (!isset($GLOBALS['test_users'][$id])) { return 'invalid_user_id'; }
    if (isset($d['role'])) { $GLOBALS['test_users'][$id]['role'] = $d['role']; $GLOBALS['role_writes'][] = [$id, $d['role']]; }
    if ($GLOBALS['reenter']) { $GLOBALS['inner_users'][] = wp_get_current_user(); }
    return $id;
}
function get_user_meta($id, $key = '', $single = false) {
    $v = $GLOBALS['test_users'][(int) $id]['meta'][$key] ?? null;
    return $single ? ($v ?? '') : (null === $v ? [] : [$v]);
}
function update_user_meta($id, $key, $value) {
    if (!isset($GLOBALS['test_users'][(int) $id])) { return false; }
    if (($GLOBALS['test_users'][(int) $id]['meta'][$key] ?? null) === (string) $value) { return false; }
    $GLOBALS['test_users'][(int) $id]['meta'][$key] = (string) $value;
    return true;
}
function get_users($args) {
    $ids = [];
    foreach ($GLOBALS['test_users'] as $id => $u) {
        if (($u['meta'][$args['meta_key']] ?? null) === $args['meta_value']) { $ids[] = (string) $id; }
    }
    sort($ids);
    return array_slice($ids, 0, $args['number'] ?? count($ids));
}
function get_role($role) {
    return in_array($role, ['administrator', 'editor', 'author', 'subscriber'], true) ? (object) ['name' => $role] : null;
}
function delete_user_meta($id, $key, $value = '') {
    if (!isset($GLOBALS['test_users'][(int) $id]['meta'][$key])) { return false; }
    unset($GLOBALS['test_users'][(int) $id]['meta'][$key]);
    return true;
}
function is_super_admin($id = false) { return in_array((int) $id, $GLOBALS['super_admins'], true); }
// `$super_admins` defined in code: grant_super_admin() changes nothing.
$GLOBALS['super_admins_in_code'] = false;
function grant_super_admin($id) {
    if ($GLOBALS['super_admins_in_code']) { return false; }
    $GLOBALS['super_admins'][] = (int) $id;
    return true;
}
// The network's admin e-mail user (or `$super_admins` in code): revoke_super_admin() refuses.
$GLOBALS['fixed_super_admins'] = [];
function revoke_super_admin($id) {
    if (in_array((int) $id, $GLOBALS['fixed_super_admins'], true)) { return false; }
    $GLOBALS['super_admins'] = array_values(array_diff($GLOBALS['super_admins'], [(int) $id]));
    return true;
}
// A user write that reaches wp_get_current_user(), as wp_update_user() and user hooks do.
$GLOBALS['reenter'] = false;
$GLOBALS['inner_users'] = [];
function wp_get_current_user() { return apply_filters('determine_current_user', false); }
function test_other_user($user) { return 99; }
class Test_REST_Request {
    public function __construct(public $method, public $route) {}
    public function get_method() { return $this->method; }
    public function get_route() { return $this->route; }
}
/// SpeedySpec's REST server in its order: the request joins `dispatching_requests`, `rest_pre_dispatch` runs, a
/// native (Plain) route answers before `rest_request_before_callbacks`, any other route after it.
if (!class_exists('WP_REST_Server')) {
    class WP_REST_Server {
        protected $dispatching_requests = [];
        public $native = [];
        public function dispatch($request) {
            $this->dispatching_requests[] = $request;
            try {
                $result = apply_filters('rest_pre_dispatch', null, $this, $request);
                if (!empty($result)) { return $result; }
                $key = strtoupper($request->get_method()) . ' ' . strtolower($request->get_route());
                if (isset($this->native[$key])) { return call_user_func($this->native[$key], $request, $this); }
                $before = apply_filters('rest_request_before_callbacks', null, [], $request);
                if ($before instanceof WP_Error) { return $before; }
                return ['served' => $request->get_route()];
            } finally {
                array_pop($this->dispatching_requests);
            }
        }
    }
}
function test_sign_out($request, $server) { $GLOBALS['signed_out'] = true; return ['signed_out' => true]; }
function test_plain($request, $server) { return ['plain' => true]; }
/// A screen that preloads a wp/v2 route internally, as rest_preload_api_request() does through rest_do_request().
function test_screen($request, $server) {
    return ['inner' => member_answer($server->dispatch(new Test_REST_Request('GET', '/wp/v2/types')))];
}
/// A plugin's screen that records when it ran.
function test_logged_screen($request, $server) { $GLOBALS['ss_log'][] = 'screen'; return ['screen' => true]; }
function member_answer($result) {
    return $result instanceof WP_Error ? ['code' => $result->code, 'status' => $result->data['status'] ?? null, 'area' => $result->data['area'] ?? null] : $result;
}
$GLOBALS['rest_server'] = new WP_REST_Server();
$GLOBALS['rest_server']->native = [
    'DELETE /ss-admin-api/v1/session' => 'test_sign_out',
    'GET /ss-admin-api/v1/session' => 'test_plain',
    'GET /wp/v2/plain' => 'test_plain',
    'POST /wp/v2/plain' => 'test_plain',
    'GET /ss-admin-api/v1/screens/edit' => 'test_screen',
    'GET /ss-admin-api/v1/screens/plugin' => 'test_logged_screen',
];
$GLOBALS['signed_out'] = false;
/// `method route` through the REST server: `before` is the refusal (code and status) or null, `answer` what it
/// answered.
function member_dispatch($method, $route) {
    $user = apply_filters('determine_current_user', false);
    $errors = apply_filters('rest_authentication_errors', null);
    $answer = member_answer($GLOBALS['rest_server']->dispatch(new Test_REST_Request($method, $route)));
    $before = isset($answer['code']) ? $answer : null;
    return json_encode(['user' => $user, 'errors' => $errors === true, 'before' => $before, 'answer' => $answer]);
}
/// WP::parse_request() firing parse_request with `rest_route` (none when null), then the front end.
function member_parse($rest_route) {
    $wp = new stdClass();
    $wp->query_vars = null === $rest_route ? [] : ['rest_route' => $rest_route];
    $GLOBALS['front_end'] = false;
    ob_start();
    do_action('parse_request', $wp);
    $GLOBALS['front_end'] = true;
    return ob_get_clean();
}
function admin_url($path = '') { return apply_filters('admin_url', 'http://member.test/wp-admin/' . $path, $path, null); }
function member_probe($cookie_user) {
    $user   = apply_filters('determine_current_user', $cookie_user);
    $again  = apply_filters('determine_current_user', false);
    $errors = apply_filters('rest_authentication_errors', null);
    if ($errors instanceof WP_Error) {
        $errors = ['code' => $errors->code, 'message' => $errors->message, 'data' => $errors->data];
    }
    return json_encode([
        'user' => $user,
        'again' => $again,
        'errors' => $errors,
        'headers' => headers_list(),
        'visible' => isset($_SERVER['SPEEDYSPEC_ASSERTION']),
        'bearer' => has_filter('determine_current_user', '_ss_admin_bearer_determine_current_user'),
    ]);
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

/// The member worker's environment.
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

/// An assertion for hub user 7.
struct Assertion {
    audience: &'static str,
    hub: &'static str,
    local_user: Option<i64>,
    link: Option<LinkRequest>,
    role: EffectiveRole,
    revision: u64,
    issued: i64,
    access: AssertedAccess,
}

impl Assertion {
    /// A first sign-in: no link, a link request for `alice`.
    fn first(role: EffectiveRole) -> Self {
        Assertion {
            audience: MEMBER,
            hub: HUB,
            local_user: None,
            link: Some(LinkRequest {
                login: "alice".into(),
                email: "alice@hub.test".into(),
                display_name: "Alice".into(),
                existing: None,
            }),
            role,
            revision: 1,
            issued: now(),
            access: AssertedAccess::ReadWrite,
        }
    }

    /// The assertion once the hub recorded `local_user`.
    fn linked(local_user: i64, role: EffectiveRole, revision: u64) -> Self {
        Assertion {
            local_user: Some(local_user),
            link: None,
            revision,
            ..Assertion::first(role)
        }
    }

    /// Signed as the hub `self.hub` signs it under the front key.
    fn sign(&self) -> String {
        self.sign_scoped(None)
    }

    /// [`Assertion::sign`], carrying an API token's `scopes`.
    fn sign_scoped(&self, scopes: Option<&[TokenScope]>) -> String {
        HmacAssertionSigner::new(&FRONT_KEY, id(self.hub))
            .sign_scoped(
                &AssertionClaims {
                    hub: id(self.hub),
                    audience: id(self.audience),
                    hub_user: 7,
                    member: MemberId::new(12).unwrap(),
                    blog: None,
                    local_user: self.local_user,
                    link: self.link.clone(),
                    role: self.role.clone(),
                    access: self.access,
                    grant_revision: self.revision,
                    admin_base: None,
                    issued: self.issued,
                    expires: self.issued + 30,
                    id: "j".into(),
                },
                scopes,
            )
            .unwrap()
    }
}

/// An API token's scopes, when a token authenticated the request.
type Scopes = Option<Vec<TokenScope>>;

/// `UserWrites` over the PHP stand-ins.
struct FakeWrites;

fn hook_value(value: &PhpValue) -> Value {
    match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(i) => Value::Int(*i),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::Str(s) => Value::Str(String::from_utf8_lossy(s).into_owned()),
        PhpValue::Array(items) => Value::Array(
            items
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        PhpKey::Int(i) => Key::Int(*i),
                        PhpKey::Str(s) => Key::Str(String::from_utf8_lossy(s).into_owned()),
                    };
                    (key, hook_value(v))
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}

fn php_call(function: &str, args: &[Value]) -> Result<Value, UserError> {
    speedyspec_php::call(&Value::Str(function.into()), args)
        .map_err(|e| UserError::Hook(e.to_string()))
}

fn write_result(value: Value) -> Result<UserWriteResult, UserError> {
    match value {
        Value::Int(id) => Ok(Ok(id)),
        Value::Str(code) => Ok(Err(UserWriteError {
            code,
            message: "refused".into(),
            data: PhpValue::Null,
        })),
        other => Err(UserError::Hook(format!("{other:?}"))),
    }
}

impl UserWrites for FakeWrites {
    fn insert_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        write_result(php_call("test_insert_user", &[hook_value(userdata)])?)
    }
    fn update_user(&self, userdata: &PhpValue) -> Result<UserWriteResult, UserError> {
        write_result(php_call("test_update_user", &[hook_value(userdata)])?)
    }
    fn username_exists(&self, username: &PhpValue) -> Result<Value, UserError> {
        php_call("test_username_exists", &[hook_value(username)])
    }
    fn create_user(
        &self,
        _: &PhpValue,
        _: &PhpValue,
        _: &PhpValue,
    ) -> Result<UserWriteResult, UserError> {
        unimplemented!("the member creates users with insert_user")
    }
    fn delete_user(&self, _: &PhpValue, _: &PhpValue) -> Result<bool, UserError> {
        unimplemented!()
    }
    fn editable_roles(&self) -> Result<Value, UserError> {
        unimplemented!()
    }
    fn email_exists(&self, _: &PhpValue) -> Result<Value, UserError> {
        unimplemented!("never looked up by e-mail")
    }
    fn validate_username(&self, _: &PhpValue) -> Result<Value, UserError> {
        unimplemented!()
    }
    fn register_new_user(&self, _: &PhpValue, _: &PhpValue) -> Result<Value, UserError> {
        unimplemented!("never sends a notification")
    }
    fn send_new_user_notifications(&self, _: &PhpValue, _: &PhpValue) -> Result<(), UserError> {
        unimplemented!("never sends a notification")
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

/// Verifies [`HUB_BEARER`], as the hub's session tokens would.
struct HubTokens;

impl SessionTokens for HubTokens {
    fn issue(&self, _: &SignedIn, _: SessionMethod) -> Result<String, TokenIssueError> {
        Ok(HUB_BEARER.to_owned())
    }
    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        if token != HUB_BEARER {
            return Err(TokenRejected::Signature);
        }
        Ok(SessionClaims {
            user: UserId(7),
            session: "verifier".into(),
            method: SessionMethod::Password,
            issued: 0,
            expires: i64::MAX,
            id: "jti".into(),
        })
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
        Ok(false)
    }
}

/// The member worker under test.
struct Member {
    php: Php,
    area: AdminArea,
    container: Rc<Container>,
}

fn run(php: &Php, code: &str) -> Result<Value, String> {
    php.eval("case", code).map_err(|e| e.to_string())
}

/// A PHP single-quoted literal.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// One member request: its params, with `UserWrites` bound when `writes`, determined from `cookie_user` as input,
/// and its database session as `session` says.
struct Request<'a> {
    assertion: Option<String>,
    params: Vec<(&'a str, String)>,
    writes: bool,
    cookie_user: i64,
    session: Session,
}

/// How the request's `ReadOnlySession` behaves.
#[derive(Clone, Copy, PartialEq)]
enum Session {
    /// Bound; locking records `lock` in PHP's `$GLOBALS['ss_log']`.
    Locks,
    /// Bound; locking fails.
    Fails,
    /// Not bound.
    Unbound,
}

/// The member's database session (fake): records each lock where the request's PHP can see its order.
struct FakeSession(Session);

impl ReadOnlySession for FakeSession {
    fn lock(&self) -> Result<(), &'static str> {
        let _ = speedyspec_php::eval("speedyspec://test/lock", "$GLOBALS['ss_log'][] = 'lock';");
        match self.0 {
            Session::Fails => Err("the database session could not be locked"),
            _ => Ok(()),
        }
    }
}

impl<'a> Request<'a> {
    fn with(assertion: Option<String>) -> Self {
        Request {
            assertion,
            params: Vec::new(),
            writes: true,
            cookie_user: 0,
            session: Session::Locks,
        }
    }
}

impl Member {
    /// A fresh PHP request with the stand-ins and no users.
    fn reset(&self) -> Result<(), String> {
        self.php.restart_request().map_err(|e| e.to_string())?;
        run(&self.php, WORDPRESS)?;
        Ok(())
    }

    /// `request` through the area's request start, the member probe, and the request end.
    fn send(&self, request: Request<'_>) -> Result<serde_json::Value, String> {
        let probe = format!("return member_probe({});", request.cookie_user);
        match self.send_to(request, &probe)? {
            Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}")),
            other => Err(format!("the probe answered {other:?}")),
        }
    }

    /// `request` through the area's request start, `probe`, and the request end: what `probe` returned, or how it
    /// failed (an `exit` is an error).
    fn send_to(&self, request: Request<'_>, probe: &str) -> Result<Value, String> {
        self.send_then(request, probe, || {})
    }

    /// [`Member::send_to`], running `then` after `probe` and before the request ends.
    fn send_then(
        &self,
        request: Request<'_>,
        probe: &str,
        then: impl FnOnce(),
    ) -> Result<Value, String> {
        run(
            &self.php,
            "header_remove(); foreach (['SPEEDYSPEC_ASSERTION', 'SPEEDYSPEC_ADMIN_BASE', 'HTTP_X_SS_ADMIN_BASE', 'HTTP_AUTHORIZATION'] as $k) { unset($_SERVER[$k]); }",
        )?;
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
        let _scope = self.container.registering(Lifetime::Request);
        if request.writes {
            self.container
                .bind_port::<dyn UserWrites>(USER_WRITES, |_, _| Ok(Rc::new(FakeWrites)));
        }
        self.container
            .bind_port::<dyn SessionTokens>(SESSION_TOKENS, |_, _| Ok(Rc::new(HubTokens)));
        let session = request.session;
        if session != Session::Unbound {
            self.container
                .bind_port::<dyn ReadOnlySession>(READ_ONLY_SESSION, move |_, _| {
                    Ok(Rc::new(FakeSession(session)))
                });
        }
        drop(_scope);
        self.area.request_start();
        let out = run(&self.php, probe);
        then();
        self.area.request_end();
        self.container.end_request();
        out
    }

    /// The API token scopes the member's admin routes hold `request` to, once its assertion is decided (as
    /// `rest_authentication_errors` decides it before any dispatch), and after the request ends.
    fn token_scopes(&self, request: Request<'_>) -> Result<(Scopes, Scopes), String> {
        let probe = format!("return member_probe({});", request.cookie_user);
        let during = std::cell::RefCell::new(None);
        self.send_then(request, &probe, || {
            *during.borrow_mut() = request_token_scopes();
        })?;
        Ok((during.into_inner(), request_token_scopes()))
    }

    /// `request` to the REST server's last check before `method route`'s callbacks.
    fn dispatch(
        &self,
        request: Request<'_>,
        method: &str,
        route: &str,
    ) -> Result<serde_json::Value, String> {
        let probe = format!(
            "return member_dispatch({}, {});",
            quote(method),
            quote(route)
        );
        match self.send_to(request, &probe)? {
            Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}")),
            other => Err(format!("the dispatch answered {other:?}")),
        }
    }

    fn eval(&self, code: &str) -> Result<Value, String> {
        run(&self.php, code)
    }
}

fn check(ok: bool, why: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(why()) }
}

/// The probe answered 401 `ss_admin_invalid_assertion` with no current user.
fn invalid_assertion(got: &serde_json::Value) -> Result<(), String> {
    check(
        (got["user"] == false || got["user"] == 0)
            && (got["again"] == false || got["again"] == 0)
            && got["errors"]["code"] == "ss_admin_invalid_assertion"
            && got["errors"]["data"]["status"] == 401,
        || format!("not 401 ss_admin_invalid_assertion: {got}"),
    )
}

/// The probe signed `user` in.
fn signed_in(got: &serde_json::Value, user: i64) -> Result<(), String> {
    check(
        got["user"] == user && got["again"] == user && got["errors"] == true,
        || format!("not signed in as {user}: {got}"),
    )
}

/// The `X-SS-Member-Link` the probe's answer carries.
fn link_header(got: &serde_json::Value) -> Option<String> {
    let prefix = format!("{}:", MEMBER_LINK_HEADER.to_ascii_lowercase());
    got["headers"].as_array()?.iter().find_map(|h| {
        let h = h.as_str()?;
        h.to_ascii_lowercase()
            .starts_with(&prefix)
            .then(|| h[prefix.len()..].trim().to_owned())
    })
}

/// The id of the local user `login`.
fn user_id(member: &Member, login: &str) -> Result<i64, String> {
    match member.eval(&format!("return test_username_exists({});", quote(login)))? {
        Value::Int(id) => Ok(id),
        other => Err(format!("no local user {login}: {other:?}")),
    }
}

fn role_of(member: &Member, user: i64) -> Result<String, String> {
    match member.eval(&format!("return $GLOBALS['test_users'][{user}]['role'];"))? {
        Value::Str(role) => Ok(role),
        other => Err(format!("{other:?}")),
    }
}

fn meta_of(member: &Member, user: i64, key: &str) -> Result<Value, String> {
    member.eval(&format!(
        "return $GLOBALS['test_users'][{user}]['meta'][{}] ?? null;",
        quote(key)
    ))
}

type Case = fn(&Member) -> Result<(), String>;

const CASES: &[(&str, Case)] = &[
    ("no_assertion_is_401", case_no_assertion),
    (
        "a_tokens_scopes_in_the_assertion_are_the_requests",
        case_token_scopes,
    ),
    ("a_bearer_valid_at_the_hub_is_still_401", case_hub_bearer),
    (
        "an_assertion_for_another_installation_is_401",
        case_other_installation,
    ),
    (
        "a_first_request_creates_alice_as_administrator",
        case_first_request,
    ),
    ("a_local_alice_is_never_taken_over", case_alice_2),
    ("a_named_local_user_is_linked", case_existing_bob),
    ("a_grant_revision_changes_the_role_once", case_revision_bump),
    (
        "a_super_admin_on_a_single_site_is_an_administrator",
        case_super_admin_single_site,
    ),
    (
        "a_role_the_member_does_not_define_is_403",
        case_unknown_role,
    ),
    (
        "an_email_already_used_locally_is_403_not_a_link",
        case_email_taken,
    ),
    ("users_unbound_is_501_users", case_users_unbound),
    ("the_admin_base_is_the_fronts_param", case_admin_base),
    (
        "nothing_carries_over_to_the_next_request",
        case_no_carry_over,
    ),
    (
        "a_network_super_admin_demoted_at_the_same_revision_loses_it_once",
        case_demoted_same_revision,
    ),
    (
        "a_grant_given_again_at_revision_1_with_another_role_is_applied",
        case_regranted_revision_1,
    ),
    (
        "an_older_assertion_in_flight_never_puts_back_the_old_role",
        case_older_assertion,
    ),
    (
        "a_local_super_admin_linked_by_name_keeps_it_under_a_role",
        case_existing_super_admin_kept,
    ),
    (
        "the_network_admin_email_user_is_not_stuck_on_403",
        case_network_admin_email,
    ),
    (
        "a_user_write_that_asks_for_the_current_user_changes_nothing",
        case_reentrant_user_write,
    ),
    (
        "a_determine_current_user_filter_at_20_is_overridden",
        case_filter_at_20,
    ),
    (
        "a_read_only_grant_may_read_but_not_write",
        case_read_only_grant,
    ),
    (
        "a_read_only_grant_locks_the_database_session_before_the_route",
        case_read_only_grant_locks_the_session,
    ),
    (
        "a_form_body_rest_route_outside_the_admin_api_is_404",
        case_body_route_outside,
    ),
    (
        "no_rest_route_is_404_and_the_front_end_never_runs",
        case_no_rest_route,
    ),
    (
        "a_rest_route_in_other_letter_case_is_still_the_admin_api",
        case_route_letter_case,
    ),
    (
        "a_matched_route_outside_the_admin_api_is_404",
        case_matched_route_outside,
    ),
    (
        "a_read_only_assertion_cannot_sign_out_through_a_plain_route",
        case_read_only_plain_write,
    ),
    (
        "a_plain_route_outside_the_admin_api_is_404",
        case_plain_route_outside,
    ),
    (
        "an_internal_wp_v2_request_inside_an_admin_request_is_served",
        case_internal_preload,
    ),
    (
        "a_super_admin_the_network_will_not_grant_is_an_administrator",
        case_super_admins_in_code,
    ),
];

/// I-1: an assertion for a request an API token authenticated at the hub carries its scopes; the member's admin
/// routes (and `sites`) hold the request to them, through `request_token_scopes`, for this request only.
fn case_token_scopes(member: &Member) -> Result<(), String> {
    member.reset()?;
    let scopes = vec![
        TokenScope::new(
            vec!["ss-admin-api/settings-*".into()],
            TokenAccess::Read,
            BlogScope::All,
        )
        .map_err(|e| format!("{e:?}"))?,
    ];
    let first = Assertion::first(EffectiveRole::Role("editor".into()));
    let (during, after) =
        member.token_scopes(Request::with(Some(first.sign_scoped(Some(&scopes)))))?;
    check(during.as_ref() == Some(&scopes), || format!("{during:?}"))?;
    check(after.is_none(), || {
        format!("kept after the request: {after:?}")
    })?;
    // An empty list allows nothing, and is still a token's.
    let alice = user_id(member, "alice")?;
    let linked = Assertion::linked(alice, EffectiveRole::Role("editor".into()), 1);
    let (during, _) = member.token_scopes(Request::with(Some(linked.sign_scoped(Some(&[])))))?;
    check(during == Some(Vec::new()), || format!("{during:?}"))?;
    // Without a token at the hub, none.
    let (during, _) = member.token_scopes(Request::with(Some(linked.sign())))?;
    check(during.is_none(), || format!("{during:?}"))?;
    // A refused assertion fails closed: no scope at all, never "no token".
    let (during, _) = member.token_scopes(Request::with(Some("not.a.token".into())))?;
    check(during == Some(Vec::new()), || format!("{during:?}"))
}

fn case_no_assertion(member: &Member) -> Result<(), String> {
    member.reset()?;
    invalid_assertion(&member.send(Request::with(None))?)?;
    // A cookie WordPress authenticated (the input user) is ignored too.
    let mut cookie = Request::with(None);
    cookie.cookie_user = 9;
    invalid_assertion(&member.send(cookie)?)?;
    // Garbage, and an expired assertion.
    invalid_assertion(&member.send(Request::with(Some("not.a.token".into())))?)?;
    let mut old = Assertion::first(EffectiveRole::Role("editor".into()));
    old.issued = now() - 120;
    invalid_assertion(&member.send(Request::with(Some(old.sign())))?)
}

fn case_hub_bearer(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("define('REST_REQUEST', true);")?;
    let mut request = Request::with(None);
    request
        .params
        .push(("HTTP_AUTHORIZATION", format!("Bearer {HUB_BEARER}")));
    let got = member.send(request)?;
    invalid_assertion(&got)?;
    check(got["bearer"] == false, || {
        format!("the bearer authenticator is installed in the member role: {got}")
    })
}

fn case_other_installation(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut other = Assertion::first(EffectiveRole::Role("editor".into()));
    other.audience = OTHER_MEMBER;
    invalid_assertion(&member.send(Request::with(Some(other.sign())))?)?;
    // Addressed to this member, but by another hub.
    let mut foreign = Assertion::first(EffectiveRole::Role("editor".into()));
    foreign.hub = OTHER_HUB;
    invalid_assertion(&member.send(Request::with(Some(foreign.sign())))?)?;
    check(
        member.eval("return count($GLOBALS['test_users']);")? == Value::Int(0),
        || "a refused assertion created a user".into(),
    )
}

fn case_first_request(member: &Member) -> Result<(), String> {
    member.reset()?;
    let first = Assertion::first(EffectiveRole::Role("administrator".into()));
    let got = member.send(Request::with(Some(first.sign())))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    check(link_header(&got) == Some(alice.to_string()), || {
        format!("no {MEMBER_LINK_HEADER}: {alice}: {got}")
    })?;
    check(got["visible"] == false, || {
        format!("the assertion stayed in $_SERVER: {got}")
    })?;
    check(role_of(member, alice)? == "administrator", || "role".into())?;
    check(
        meta_of(member, alice, "speedyspec_hub_link")? == Value::Str(format!("{HUB}:7")),
        || "the link mark".into(),
    )?;
    // Created with a random password the response never shows, and no notification (the fake refuses one).
    let inserted = member.eval("return json_encode($GLOBALS['inserted']);")?;
    let Value::Str(inserted) = inserted else {
        return Err("inserted".into());
    };
    let inserted: serde_json::Value = serde_json::from_str(&inserted).map_err(|e| e.to_string())?;
    check(
        inserted[0]["pass_length"].as_u64().is_some_and(|n| n >= 32)
            && inserted[0]["keys"]
                .as_array()
                .is_some_and(|keys| keys.iter().any(|k| k == "user_email")),
        || format!("{inserted}"),
    )?;
    // The next request (the hub recorded the link) creates nothing and sends no header.
    let next = member.send(Request::with(Some(
        Assertion::linked(alice, EffectiveRole::Role("administrator".into()), 1).sign(),
    )))?;
    signed_in(&next, alice)?;
    check(link_header(&next).is_none(), || format!("{next}"))?;
    check(
        member.eval("return count($GLOBALS['test_users']);")? == Value::Int(1),
        || "a second user".into(),
    )
}

fn case_alice_2(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("test_seed(1, 'alice', 'alice@member.test');")?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("editor".into())).sign(),
    )))?;
    let created = user_id(member, "alice-2")?;
    signed_in(&got, created)?;
    check(link_header(&got) == Some(created.to_string()), || {
        format!("{got}")
    })?;
    check(role_of(member, 1)? == "subscriber", || {
        "alice's role changed".into()
    })?;
    check(
        meta_of(member, 1, "speedyspec_hub_link")? == Value::Null,
        || "alice was linked".into(),
    )
}

fn case_existing_bob(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("test_seed(4, 'bob', 'bob@member.test');")?;
    let mut first = Assertion::first(EffectiveRole::Role("author".into()));
    if let Some(link) = &mut first.link {
        link.existing = Some("bob".into());
    }
    let got = member.send(Request::with(Some(first.sign())))?;
    signed_in(&got, 4)?;
    check(link_header(&got).as_deref() == Some("4"), || {
        format!("{got}")
    })?;
    check(role_of(member, 4)? == "author", || "bob's role".into())?;
    check(
        member.eval("return test_username_exists('alice');")? == Value::Bool(false),
        || "alice was created".into(),
    )
}

fn case_revision_bump(member: &Member) -> Result<(), String> {
    member.reset()?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("editor".into())).sign(),
    )))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    check(role_of(member, alice)? == "editor", || "editor".into())?;
    for _ in 0..2 {
        signed_in(
            &member.send(Request::with(Some(
                Assertion::linked(alice, EffectiveRole::Role("author".into()), 2).sign(),
            )))?,
            alice,
        )?;
    }
    check(role_of(member, alice)? == "author", || "author".into())?;
    let writes = member.eval("return json_encode($GLOBALS['role_writes']);")?;
    check(
        writes == Value::Str(format!("[[{alice},\"editor\"],[{alice},\"author\"]]")),
        || format!("the role changed more than once per revision: {writes:?}"),
    )
}

fn case_super_admin_single_site(member: &Member) -> Result<(), String> {
    member.reset()?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::SuperAdmin).sign(),
    )))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    check(role_of(member, alice)? == "administrator", || {
        "administrator".into()
    })?;
    check(
        member.eval("return count($GLOBALS['super_admins']);")? == Value::Int(0),
        || "a single site has no super admins".into(),
    )
}

fn case_unknown_role(member: &Member) -> Result<(), String> {
    member.reset()?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("shop_manager".into())).sign(),
    )))?;
    check(
        (got["user"] == false || got["user"] == 0)
            && got["errors"]["code"] == "ss_admin_no_local_user"
            && got["errors"]["data"]["status"] == 403
            && got["errors"]["message"]
                .as_str()
                .is_some_and(|m| m.contains("shop_manager")),
        || format!("{got}"),
    )
}

fn case_email_taken(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("test_seed(1, 'someone', 'alice@hub.test');")?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("editor".into())).sign(),
    )))?;
    check(
        (got["user"] == false || got["user"] == 0)
            && got["errors"]["code"] == "ss_admin_no_local_user"
            && got["errors"]["data"]["status"] == 403,
        || format!("{got}"),
    )?;
    check(
        meta_of(member, 1, "speedyspec_hub_link")? == Value::Null,
        || "the user with the same e-mail was linked".into(),
    )
}

fn case_users_unbound(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut request = Request::with(Some(
        Assertion::first(EffectiveRole::Role("editor".into())).sign(),
    ));
    request.writes = false;
    let got = member.send(request)?;
    check(
        (got["user"] == false || got["user"] == 0)
            && got["errors"]["code"] == "ss_admin_unavailable"
            && got["errors"]["data"]["status"] == 501
            && got["errors"]["data"]["area"] == "users",
        || format!("{got}"),
    )
}

fn case_admin_base(member: &Member) -> Result<(), String> {
    member.reset()?;
    let set = |params: &[(&str, &str)]| -> Result<Value, String> {
        member.eval(
            "foreach (['SPEEDYSPEC_ADMIN_BASE', 'HTTP_X_SS_ADMIN_BASE'] as $k) { unset($_SERVER[$k]); }",
        )?;
        for (name, value) in params {
            member.eval(&format!("$_SERVER['{name}'] = {};", quote(value)))?;
        }
        member.area.request_start();
        let url = member.eval("return admin_url('edit.php');");
        member.area.request_end();
        url
    };
    let url = set(&[
        (ADMIN_BASE_PARAM, "https://admin.example.com/app/"),
        ("HTTP_X_SS_ADMIN_BASE", "https://evil.example/"),
    ])?;
    check(
        url == Value::Str("https://admin.example.com/app/edit.php".into()),
        || format!("{url:?}"),
    )?;
    // The client's header alone moves nothing.
    let url = set(&[("HTTP_X_SS_ADMIN_BASE", "https://admin.example.com/app/")])?;
    check(
        url == Value::Str("http://member.test/wp-admin/edit.php".into()),
        || format!("{url:?}"),
    )?;
    // A base that is not a plain http(s) URL moves nothing.
    for bad in [
        "javascript:alert(1)//",
        "https://admin.example.com/a/../",
        "https://user@admin.example.com/",
        "https://admin.example.com/a?x=1",
    ] {
        let url = set(&[(ADMIN_BASE_PARAM, bad)])?;
        check(
            url == Value::Str("http://member.test/wp-admin/edit.php".into()),
            || format!("{bad}: {url:?}"),
        )?;
    }
    Ok(())
}

fn case_no_carry_over(member: &Member) -> Result<(), String> {
    member.reset()?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("editor".into())).sign(),
    )))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    // The next request starts without the last one ending, and has no assertion.
    member.area.request_start();
    member.eval("header_remove();")?;
    let next = member.eval("return member_probe(0);")?;
    member.area.request_end();
    let Value::Str(next) = next else {
        return Err("probe".into());
    };
    let next: serde_json::Value = serde_json::from_str(&next).map_err(|e| e.to_string())?;
    invalid_assertion(&next)
}

/// The grant last applied to `user`, as the member recorded it.
fn applied_of(member: &Member, user: i64) -> Result<serde_json::Value, String> {
    match meta_of(member, user, "speedyspec_hub_grant_applied")? {
        Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}")),
        other => Err(format!("no applied grant: {other:?}")),
    }
}

fn super_admins(member: &Member) -> Result<Value, String> {
    member.eval("return json_encode($GLOBALS['super_admins']);")
}

/// A request signed for `alice` (already linked) with `role` at `revision`, issued at `issued`.
fn linked_at(alice: i64, role: EffectiveRole, revision: u64, issued: i64) -> Request<'static> {
    let mut assertion = Assertion::linked(alice, role, revision);
    assertion.issued = issued;
    Request::with(Some(assertion.sign()))
}

fn case_demoted_same_revision(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("$GLOBALS['multisite'] = true;")?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::SuperAdmin).sign(),
    )))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    check(
        super_admins(member)? == Value::Str(format!("[{alice}]")),
        || "the hub's super admin is a network super admin".into(),
    )?;
    check(
        meta_of(member, alice, "speedyspec_hub_granted_super_admin")? == Value::Str("1".into()),
        || "granted by the hub".into(),
    )?;
    // Demoted on the hub: the grant's revision did not change.
    for _ in 0..2 {
        signed_in(
            &member.send(linked_at(
                alice,
                EffectiveRole::Role("editor".into()),
                1,
                now(),
            ))?,
            alice,
        )?;
    }
    check(super_admins(member)? == Value::Str("[]".into()), || {
        "still a super admin".into()
    })?;
    check(role_of(member, alice)? == "editor", || "editor".into())?;
    let applied = applied_of(member, alice)?;
    check(
        applied["grv"] == 1 && applied["role"] == "editor" && applied["iat"].is_i64(),
        || format!("{applied}"),
    )?;
    let writes = member.eval("return json_encode($GLOBALS['role_writes']);")?;
    check(
        writes == Value::Str(format!("[[{alice},\"editor\"]]")),
        || format!("demoted more than once: {writes:?}"),
    )
}

fn case_regranted_revision_1(member: &Member) -> Result<(), String> {
    member.reset()?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("administrator".into())).sign(),
    )))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    // Deleted and given again: revision 1 again, another role.
    signed_in(
        &member.send(linked_at(
            alice,
            EffectiveRole::Role("subscriber".into()),
            1,
            now(),
        ))?,
        alice,
    )?;
    check(role_of(member, alice)? == "subscriber", || {
        format!("kept {}", role_of(member, alice).unwrap_or_default())
    })
}

fn case_older_assertion(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut first = Assertion::first(EffectiveRole::Role("editor".into()));
    first.issued = now() - 5;
    signed_in(&member.send(Request::with(Some(first.sign())))?, 1)?;
    let alice = user_id(member, "alice")?;
    signed_in(
        &member.send(linked_at(
            alice,
            EffectiveRole::Role("author".into()),
            2,
            now(),
        ))?,
        alice,
    )?;
    // Revision 1's editor assertion, issued before, lands last.
    signed_in(
        &member.send(linked_at(
            alice,
            EffectiveRole::Role("editor".into()),
            1,
            now() - 5,
        ))?,
        alice,
    )?;
    check(role_of(member, alice)? == "author", || {
        format!("{} put back", role_of(member, alice).unwrap_or_default())
    })
}

fn case_existing_super_admin_kept(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval(
        "$GLOBALS['multisite'] = true; test_seed(4, 'bob', 'bob@member.test'); $GLOBALS['super_admins'] = [4];",
    )?;
    let mut first = Assertion::first(EffectiveRole::Role("editor".into()));
    if let Some(link) = &mut first.link {
        link.existing = Some("bob".into());
    }
    signed_in(&member.send(Request::with(Some(first.sign())))?, 4)?;
    check(role_of(member, 4)? == "editor", || "editor".into())?;
    check(super_admins(member)? == Value::Str("[4]".into()), || {
        "a local super admin the hub never granted was revoked".into()
    })
}

fn case_network_admin_email(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("$GLOBALS['multisite'] = true;")?;
    signed_in(
        &member.send(Request::with(Some(
            Assertion::first(EffectiveRole::SuperAdmin).sign(),
        )))?,
        1,
    )?;
    // Now the network's admin e-mail user: revoke_super_admin() refuses.
    member.eval("$GLOBALS['fixed_super_admins'] = [1];")?;
    for _ in 0..2 {
        signed_in(
            &member.send(linked_at(1, EffectiveRole::Role("editor".into()), 2, now()))?,
            1,
        )?;
    }
    check(role_of(member, 1)? == "editor", || "editor".into())
}

fn case_reentrant_user_write(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("$GLOBALS['reenter'] = true;")?;
    let got = member.send(Request::with(Some(
        Assertion::first(EffectiveRole::Role("editor".into())).sign(),
    )))?;
    let alice = user_id(member, "alice")?;
    signed_in(&got, alice)?;
    let inner = member.eval("return json_encode($GLOBALS['inner_users']);")?;
    check(inner == Value::Str("[false]".into()), || {
        format!("the write's own wp_get_current_user(): {inner:?}")
    })?;
    // The next request decides afresh, and the role write asks again.
    signed_in(
        &member.send(linked_at(
            alice,
            EffectiveRole::Role("author".into()),
            2,
            now(),
        ))?,
        alice,
    )?;
    check(role_of(member, alice)? == "author", || "author".into())
}

fn case_filter_at_20(member: &Member) -> Result<(), String> {
    member.reset()?;
    signed_in(
        &member.send(Request::with(Some(
            Assertion::first(EffectiveRole::Role("editor".into())).sign(),
        )))?,
        1,
    )?;
    member.eval("add_filter('determine_current_user', 'test_other_user', 20);")?;
    let got = member.send(linked_at(1, EffectiveRole::Role("editor".into()), 1, now()));
    member.eval("remove_filter('determine_current_user', 'test_other_user', 20);")?;
    signed_in(&got?, 1)
}

fn case_read_only_grant(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut first = Assertion::first(EffectiveRole::Role("editor".into()));
    first.access = AssertedAccess::ReadOnly;
    let token = first.sign();
    for method in ["GET", "HEAD", "OPTIONS"] {
        let got = member.dispatch(
            Request::with(Some(token.clone())),
            method,
            "/ss-admin-api/v1/router",
        )?;
        check(
            got["user"] == 1 && got["errors"] == true && got["before"].is_null(),
            || format!("{method}: {got}"),
        )?;
    }
    // A write, however it was spelled (WordPress applied any method override already).
    for method in ["POST", "PUT", "PATCH", "DELETE"] {
        let got = member.dispatch(
            Request::with(Some(token.clone())),
            method,
            "/ss-admin-api/v1/settings/general",
        )?;
        check(
            got["before"]["code"] == "ss_admin_read_only" && got["before"]["status"] == 403,
            || format!("{method}: {got}"),
        )?;
    }
    // A read-write grant may write.
    let got = member.dispatch(
        linked_at(1, EffectiveRole::Role("editor".into()), 1, now()),
        "POST",
        "/ss-admin-api/v1/settings/general",
    )?;
    check(got["before"].is_null(), || format!("{got}"))
}

/// `rest_route` through `parse_request`: the status and body when the member ended the request, else `None`.
fn parse(member: &Member, rest_route: Option<&str>) -> Result<Option<(Value, Value)>, String> {
    let token = Assertion::first(EffectiveRole::Role("editor".into())).sign();
    let mut request = Request::with(Some(token));
    request.params.push(("REQUEST_METHOD", "POST".into()));
    let route = rest_route.map_or("null".to_owned(), quote);
    match member.send_to(request, &format!("return member_parse({route});")) {
        Ok(_) => Ok(None),
        Err(why) if why.contains("exit") => {
            let status = member.eval("return http_response_code();")?;
            let body = member.eval("return ob_get_clean();")?;
            Ok(Some((status, body)))
        }
        Err(why) => Err(why),
    }
}

/// The member ended the request with WordPress's 404 `rest_no_route`, before the front end.
fn no_route(member: &Member, ended: Option<(Value, Value)>, what: &str) -> Result<(), String> {
    let Some((status, body)) = ended else {
        return Err(format!("{what}: the request went on"));
    };
    let Value::Str(body) = body else {
        return Err(format!("{what}: no body"));
    };
    let body: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("{what}: {e}: {body}"))?;
    check(
        status == Value::Int(404)
            && body["code"] == "rest_no_route"
            && body["data"]["status"] == 404,
        || format!("{what}: {status:?} {body}"),
    )?;
    check(
        member.eval("return $GLOBALS['front_end'];")? == Value::Bool(false),
        || format!("{what}: the front end ran"),
    )
}

fn case_body_route_outside(member: &Member) -> Result<(), String> {
    member.reset()?;
    // WP::parse_request() took `rest_route` from the form body, ahead of the path.
    member.eval("$_POST['rest_route'] = '/wp/v2/users';")?;
    let ended = parse(member, Some("/wp/v2/users"))?;
    member.eval("unset($_POST['rest_route']);")?;
    no_route(member, ended, "/wp/v2/users")?;
    for outside in [
        "/ss-admin-api/v10/router",
        "/ss-admin-api/v1x",
        "ss-admin-api/v1/router/../../../wp/v2/users",
        "/ss-admin-api/v1/../../wp/v2/users",
        "/ss-admin-api/v1\\..\\wp",
        "/batch/v1",
    ] {
        member.reset()?;
        let ended = parse(member, Some(outside))?;
        no_route(member, ended, outside)?;
    }
    Ok(())
}

fn case_no_rest_route(member: &Member) -> Result<(), String> {
    for (route, what) in [(None, "none"), (Some(""), "empty"), (Some("0"), "0")] {
        member.reset()?;
        let ended = parse(member, route)?;
        no_route(member, ended, what)?;
    }
    Ok(())
}

fn case_route_letter_case(member: &Member) -> Result<(), String> {
    for route in [
        "/SS-ADMIN-API/v1/router",
        "/ss-admin-api/V1/sites/",
        "/ss-admin-api/v1",
    ] {
        member.reset()?;
        check(parse(member, Some(route))?.is_none(), || {
            format!("{route} was refused")
        })?;
        check(
            member.eval("return $GLOBALS['front_end'];")? == Value::Bool(true),
            || format!("{route}: parse_request did not go on"),
        )?;
        let got = member.dispatch(
            Request::with(Some(
                Assertion::first(EffectiveRole::Role("editor".into())).sign(),
            )),
            "POST",
            route,
        )?;
        check(got["before"].is_null(), || format!("{route}: {got}"))?;
    }
    Ok(())
}

fn case_matched_route_outside(member: &Member) -> Result<(), String> {
    member.reset()?;
    let token = Assertion::first(EffectiveRole::Role("editor".into())).sign();
    signed_in(&member.send(Request::with(Some(token)))?, 1)?;
    for route in ["/wp/v2/users", "/batch/v1", "/"] {
        let got = member.dispatch(
            linked_at(1, EffectiveRole::Role("editor".into()), 1, now()),
            "GET",
            route,
        )?;
        check(
            got["before"]["code"] == "rest_no_route" && got["before"]["status"] == 404,
            || format!("{route}: {got}"),
        )?;
    }
    Ok(())
}

/// `request`'s `GET /ss-admin-api/v1/screens/plugin` (a plugin's screen), with the order of the session's locks and
/// the screen's run in `log`.
fn locked_read(member: &Member, request: Request<'_>) -> Result<serde_json::Value, String> {
    let probe = "$GLOBALS['ss_log'] = []; $got = json_decode(member_dispatch('GET', '/ss-admin-api/v1/screens/plugin'), true); $GLOBALS['ss_log'][] = 'answered'; $got['log'] = $GLOBALS['ss_log']; return json_encode($got);";
    match member.send_to(request, probe)? {
        Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}")),
        other => Err(format!("the dispatch answered {other:?}")),
    }
}

fn case_read_only_grant_locks_the_session(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut first = Assertion::first(EffectiveRole::Role("editor".into()));
    first.access = AssertedAccess::ReadOnly;
    let token = first.sign();
    // A read-only grant on this read-write connection: the session is locked once, before the route answers.
    let got = locked_read(member, Request::with(Some(token.clone())))?;
    check(
        got["user"] == 1
            && got["before"].is_null()
            && got["log"] == serde_json::json!(["lock", "screen", "answered"]),
        || format!("{got}"),
    )?;
    // A read-write grant leaves the session as the connection opens it.
    let got = locked_read(
        member,
        linked_at(1, EffectiveRole::Role("editor".into()), 1, now()),
    )?;
    check(
        got["before"].is_null() && got["log"] == serde_json::json!(["screen", "answered"]),
        || format!("{got}"),
    )?;
    // A session that cannot be locked refuses the request: nobody is signed in and nothing is served.
    let mut failing = Request::with(Some(token.clone()));
    failing.session = Session::Fails;
    let got = locked_read(member, failing)?;
    check(
        got["user"] == false
            && got["before"]["code"] == "ss_admin_database_unavailable"
            && got["before"]["status"] == 503
            && !got["log"].to_string().contains("screen"),
        || format!("{got}"),
    )?;
    // So does a member with no session port bound.
    let mut unbound = Request::with(Some(token));
    unbound.session = Session::Unbound;
    let got = locked_read(member, unbound)?;
    check(
        got["user"] == false
            && got["before"]["code"] == "ss_admin_unavailable"
            && got["before"]["status"] == 501
            && got["before"]["area"] == "database"
            && !got["log"].to_string().contains("screen"),
        || format!("{got}"),
    )
}

fn case_read_only_plain_write(member: &Member) -> Result<(), String> {
    member.reset()?;
    let mut first = Assertion::first(EffectiveRole::Role("editor".into()));
    first.access = AssertedAccess::ReadOnly;
    let token = first.sign();
    let got = member.dispatch(
        Request::with(Some(token.clone())),
        "DELETE",
        "/ss-admin-api/v1/session",
    )?;
    check(
        got["before"]["code"] == "ss_admin_read_only" && got["before"]["status"] == 403,
        || format!("{got}"),
    )?;
    check(
        member.eval("return $GLOBALS['signed_out'];")? == Value::Bool(false),
        || "a read-only assertion signed out".into(),
    )?;
    // Reading the same Plain route is allowed.
    let got = member.dispatch(
        Request::with(Some(token)),
        "GET",
        "/ss-admin-api/v1/session",
    )?;
    check(got["answer"]["plain"] == true, || format!("{got}"))
}

fn case_plain_route_outside(member: &Member) -> Result<(), String> {
    member.reset()?;
    let token = Assertion::first(EffectiveRole::Role("editor".into())).sign();
    for method in ["GET", "POST"] {
        let got = member.dispatch(Request::with(Some(token.clone())), method, "/wp/v2/plain")?;
        check(
            got["before"]["code"] == "rest_no_route" && got["before"]["status"] == 404,
            || format!("{method}: {got}"),
        )?;
    }
    Ok(())
}

fn case_internal_preload(member: &Member) -> Result<(), String> {
    member.reset()?;
    let token = Assertion::first(EffectiveRole::Role("editor".into())).sign();
    let got = member.dispatch(
        Request::with(Some(token)),
        "GET",
        "/ss-admin-api/v1/screens/edit",
    )?;
    check(got["answer"]["inner"]["served"] == "/wp/v2/types", || {
        format!("the screen's internal request was refused: {got}")
    })
}

fn case_super_admins_in_code(member: &Member) -> Result<(), String> {
    member.reset()?;
    member.eval("$GLOBALS['multisite'] = true; $GLOBALS['super_admins_in_code'] = true;")?;
    for _ in 0..2 {
        signed_in(
            &member.send(Request::with(Some(
                Assertion::first(EffectiveRole::SuperAdmin).sign(),
            )))?,
            1,
        )?;
    }
    check(role_of(member, 1)? == "administrator", || {
        "administrator".into()
    })?;
    check(super_admins(member)? == Value::Str("[]".into()), || {
        "super admins".into()
    })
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
