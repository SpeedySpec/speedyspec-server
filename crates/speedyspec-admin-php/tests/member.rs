//! A member worker (`SPEEDYSPEC_APP_ROLE=admin-api-member`) trusts only the front's assertion: no assertion, a bad
//! one, a cookie or a bearer the hub would accept are 401 `ss_admin_invalid_assertion`; a verified one makes the hub
//! user's linked local user current, linking a named one or creating one (never taking over a local user of the same
//! login), applies the grant's role once per revision, and names a new link in `X-SS-Member-Link`. The admin base is
//! the front's `SPEEDYSPEC_ADMIN_BASE`, never the client's `X-SS-Admin-Base`.
//!
//! WordPress's users, meta, roles and super admins are small PHP stand-ins over `$GLOBALS`; the users area's
//! `UserWrites` is a fake that calls them. Each case runs in one PHP request, and each of its member requests is the
//! area's `request_start`, the filters WordPress applies, then `request_end`. PHP boots once per process, so this
//! file has its own `main()` (`harness = false`).

use std::process::ExitCode;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin_members::HmacAssertionSigner;
use speedyspec_admin_members_contracts::{
    AssertedAccess, AssertionClaims, AssertionSigner, EffectiveRole, InstallationId, LinkRequest,
    MemberId,
};
use speedyspec_admin_php::{AdminArea, AdminHosting, INSTALLATION_ID_ENV, MembersServices};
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
function is_super_admin($id = false) { return in_array((int) $id, $GLOBALS['super_admins'], true); }
function grant_super_admin($id) { $GLOBALS['super_admins'][] = (int) $id; return true; }
function revoke_super_admin($id) { $GLOBALS['super_admins'] = array_values(array_diff($GLOBALS['super_admins'], [(int) $id])); return true; }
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
        HmacAssertionSigner::new(&FRONT_KEY, id(self.hub))
            .sign(&AssertionClaims {
                hub: id(self.hub),
                audience: id(self.audience),
                hub_user: 7,
                member: MemberId::new(12).unwrap(),
                blog: None,
                local_user: self.local_user,
                link: self.link.clone(),
                role: self.role.clone(),
                access: AssertedAccess::ReadWrite,
                grant_revision: self.revision,
                admin_base: None,
                issued: self.issued,
                expires: self.issued + 30,
                id: "j".into(),
            })
            .unwrap()
    }
}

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

/// One member request: its params, with `UserWrites` bound when `writes`, determined from `cookie_user` as input.
struct Request<'a> {
    assertion: Option<String>,
    params: Vec<(&'a str, String)>,
    writes: bool,
    cookie_user: i64,
}

impl<'a> Request<'a> {
    fn with(assertion: Option<String>) -> Self {
        Request {
            assertion,
            params: Vec::new(),
            writes: true,
            cookie_user: 0,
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
        drop(_scope);
        self.area.request_start();
        let out = run(
            &self.php,
            &format!("return member_probe({});", request.cookie_user),
        );
        self.area.request_end();
        self.container.end_request();
        match out? {
            Value::Str(json) => serde_json::from_str(&json).map_err(|e| format!("{e}: {json}")),
            other => Err(format!("the probe answered {other:?}")),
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
];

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
        secrets: Rc::new(|| Err(SecretsError::Unavailable("none".into()))),
        scope: Rc::new(SingleSite),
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
