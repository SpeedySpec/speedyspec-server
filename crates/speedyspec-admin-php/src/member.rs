//! A connected installation's worker (`SPEEDYSPEC_APP_ROLE=admin-api-member`): it trusts only the runtime front's
//! assertion.
//!
//! The front sends each request the hub's assertion in [`ASSERTION_PARAM`], a param it strips from every client
//! request. As the request starts, before any script, the assertion is taken out of `$_SERVER` (no plugin reads it)
//! and kept for this request. `_ss_admin_member_determine_current_user` (on `determine_current_user` at 19, and again
//! last, so that nothing after it changes the answer) verifies it with the member's own assertion secret
//! ([`MEMBER_ASSERTION_KEY_ENV`], read once at boot), for this installation ([`INSTALLATION_ID_ENV`]) from its hub
//! ([`HUB_INSTALLATION_ID_ENV`]), and answers the local user [`sign_in`] finds or makes, whatever user it was given:
//! a cookie, an application password or a hub bearer never authenticates here, and the bearer authenticator is not
//! installed. `_ss_admin_member_authentication_errors` (`rest_authentication_errors` at 90) answers 401
//! `ss_admin_invalid_assertion` for a missing or refused assertion, 403 `ss_admin_no_local_user` when there is no
//! local user, 501 `ss_admin_unavailable` area `users` when the users area is not bound, and `true` once signed in
//! (an assertion is not an ambient credential, so no cookie nonce is asked for).
//!
//! An assertion for a request an API token authenticated at the hub carries the token's scopes as they reach this
//! member (`scp`); the member's admin routes hold the request to them exactly as the hub's hold a token request
//! ([`crate::request_token_scopes`] answers them here), and `sites` lists what they reach.
//!
//! While the assertion is being decided, a user write that asks for the current user (`wp_update_user()` and user
//! hooks call `wp_get_current_user()`) re-enters `determine_current_user`: it is answered `false` and nothing is
//! remembered, so only the outer decision counts.
//!
//! A new link (a local user the hub does not know yet) is named in [`MEMBER_LINK_HEADER`]; the front removes it from
//! the answer and records it at the hub.
//!
//! The worker serves the admin API and nothing else (P38), whatever the runtime's path check let through (a form
//! body's `rest_route` is WordPress's to read, and the front never reads bodies):
//! - `_ss_admin_member_route_guard` (`parse_request`, first, before `rest_api_loaded` at 10) ends the request with
//!   WordPress's 404 `rest_no_route` when the `rest_route` WordPress parsed is missing, empty or outside
//!   `ss-admin-api/v1` (letter case ignored, as WordPress's routes match), so no other route and no front end runs;
//! - `_ss_admin_member_request_guard` (`rest_pre_dispatch`, last; the REST server runs it first in every dispatch,
//!   before native (Plain) routes, operations and legacy routes alike, once the method override is applied) answers
//!   404 `rest_no_route` for the outermost request the server serves when its route is outside `ss-admin-api/v1`
//!   (internal `rest_do_request()` calls, such as a screen's `wp/v2` preloads, are the member's own code and pass),
//!   and the hub's 403 `ss_admin_read_only` for any request's write (any method but `GET`, `HEAD`, `OPTIONS`) when
//!   the assertion's access or the member's connection is read-only (P40).
//!
//! The local users are reached through [`PhpLocalUsers`] (Adapter): the users area's `UserWrites` port for logins,
//! creation and roles, WordPress's own functions for user meta, roles and super admins. A linked user signs in with
//! `UserWrites` unbound (finding the link and reading what was applied need only user meta); only creating a user and
//! changing a role answer 501 area `users` then. A new local user gets a random password nobody is told, and no
//! notification is sent. A network that will not revoke a super admin the hub granted (its admin e-mail,
//! `$super_admins` in code) is logged with a fixed description, and the role still applies.
//!
//! Patterns: Adapter ([`PhpLocalUsers`] behind the members crate's `LocalUsers` port), Application Service (the
//! members crate's `sign_in`, called once per request and remembered), Guard Clause ([`route_guard`],
//! [`request_guard`]).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::{AdminError, UNAVAILABLE_CODE, UNAVAILABLE_MESSAGE};
use speedyspec_admin_members::{
    HmacAssertionSigner, LocalUsers, MEMBER_GRANT_ROLES, MemberGrantRoles, NewLocalUser,
    READ_ONLY_SESSION, ReadOnlySession, ScopedAssertionSigner, ScopedClaims, WordPressMemberRoles,
    is_write, read_only_refusal, sign_in,
};
use speedyspec_admin_members_contracts::{
    AssertedAccess, InstallationId, MEMBER_ROLES, MemberRoles, MembersError,
};
use speedyspec_container::Container;
use speedyspec_front_wire::{
    ASSERTION_PARAM, HUB_INSTALLATION_ID_ENV, MEMBER_ACCESS_ENV, MEMBER_ASSERTION_KEY_ENV,
    MEMBER_LINK_HEADER,
};
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_tokens_contracts::TokenScope;
use speedyspec_wp_users_contracts::{USER_WRITES, UserWrites};
use zeroize::{Zeroize, Zeroizing};

use crate::admin_request::in_admin_namespace;
use crate::admit::hex_key_from_env;
use crate::members::{INSTALLATION_ID_ENV, installation_from_env};
use crate::wp::{call, error_log, object_vars, prop, text_of, truthy};

/// The `determine_current_user` callback.
pub(crate) const DETERMINE_CURRENT_USER: &str = "_ss_admin_member_determine_current_user";
/// The `rest_authentication_errors` callback.
pub(crate) const AUTHENTICATION_ERRORS: &str = "_ss_admin_member_authentication_errors";
/// The `parse_request` callback.
pub(crate) const ROUTE_GUARD: &str = "_ss_admin_member_route_guard";
/// The `rest_pre_dispatch` callback.
pub(crate) const REQUEST_GUARD: &str = "_ss_admin_member_request_guard";

/// WordPress's answer for a route it does not have.
const NO_ROUTE_CODE: &str = "rest_no_route";
/// WordPress's message for [`NO_ROUTE_CODE`].
const NO_ROUTE_MESSAGE: &str = "No route was found matching the URL and request method.";

/// The priority the brief gives the assertion on `determine_current_user`: ahead of WordPress's application passwords
/// and logged-in cookie (20).
const DETERMINE_PRIORITY: i64 = 19;

/// The value of [`MEMBER_ACCESS_ENV`] for a connection that may write; anything else is read-only.
const READ_WRITE: &str = "read-write";

/// What a member worker verifies assertions with: its own secret, never the front key (P34).
pub struct MemberAuth {
    signer: HmacAssertionSigner,
    installation: InstallationId,
    read_only: bool,
}

impl std::fmt::Debug for MemberAuth {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MemberAuth")
            .field("installation", &self.installation)
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

impl MemberAuth {
    /// Whether the member's connection is read-only.
    pub(crate) fn read_only(&self) -> bool {
        self.read_only
    }
}

/// A member worker's [`MemberAuth`] from `env`: this installation ([`INSTALLATION_ID_ENV`]), its hub
/// ([`HUB_INSTALLATION_ID_ENV`]), its assertion secret ([`MEMBER_ASSERTION_KEY_ENV`], 64 hex characters) and its
/// access ([`MEMBER_ACCESS_ENV`]; anything but `read-write` is read-only).
///
/// # Errors
///
/// A message naming the variable, never its value, when one is missing or malformed: a member worker without them
/// must not serve.
pub(crate) fn auth_from_env(env: &[(String, String)]) -> Result<MemberAuth, String> {
    let installation = installation_from_env(env)?
        .ok_or_else(|| format!("{INSTALLATION_ID_ENV} must be set in a member worker"))?;
    let hub = env
        .iter()
        .rev()
        .find(|(k, v)| k == HUB_INSTALLATION_ID_ENV && !v.is_empty())
        .ok_or_else(|| format!("{HUB_INSTALLATION_ID_ENV} must be set in a member worker"))
        .and_then(|(_, v)| {
            InstallationId::parse(v).map_err(|_| {
                format!("{HUB_INSTALLATION_ID_ENV} must be a lowercase hyphenated UUID")
            })
        })?;
    let key = hex_key_from_env(env, MEMBER_ASSERTION_KEY_ENV)?
        .ok_or_else(|| format!("{MEMBER_ASSERTION_KEY_ENV} must be set in a member worker"))?;
    let read_only = connection_read_only(env);
    Ok(MemberAuth {
        signer: HmacAssertionSigner::member(&key, installation, hub),
        installation,
        read_only,
    })
}

/// Whether a member worker with `env` is read-only by its connection: its [`MEMBER_ACCESS_ENV`] (the last one) is
/// anything but `read-write`, unset included. The worker's routes and its database session both follow it.
pub fn connection_read_only(env: &[(String, String)]) -> bool {
    !env.iter()
        .rev()
        .find(|(k, _)| k == MEMBER_ACCESS_ENV)
        .is_some_and(|(_, v)| v == READ_WRITE)
}

/// Binds [`WordPressMemberRoles`] over [`PhpLocalUsers`] at [`MEMBER_ROLES`] (PHP or a plugin may bind its own).
pub(crate) fn bind_roles(container: &Rc<Container>, read_only: bool) {
    let users: Rc<dyn LocalUsers> = Rc::new(PhpLocalUsers {
        container: Rc::downgrade(container),
    });
    let roles = Rc::new(WordPressMemberRoles::new(users, read_only));
    let grants: Rc<dyn MemberGrantRoles> = roles.clone();
    let contract: Rc<dyn MemberRoles> = roles;
    container
        .singleton_port::<dyn MemberGrantRoles>(MEMBER_GRANT_ROLES, move |_, _| Ok(grants.clone()));
    container.singleton_port::<dyn MemberRoles>(MEMBER_ROLES, move |_, _| Ok(contract.clone()));
}

/// Why the request is refused: its status, code, message and unavailable area.
#[derive(Clone)]
pub(crate) struct Refusal {
    pub(crate) status: u16,
    pub(crate) code: String,
    pub(crate) message: String,
    pub(crate) area: Option<&'static str>,
}

/// What the assertion decided for this request.
#[derive(Clone)]
enum Outcome {
    /// The local user, whether it may only read (the assertion's access or the member's connection), the blog of
    /// the network the assertion was signed for, and the scopes of the API token that authenticated the hub's request.
    SignedIn {
        user: i64,
        read_only: bool,
        blog: Option<u64>,
        scopes: Option<Vec<TokenScope>>,
    },
    Refused(Refusal),
}

thread_local! {
    /// The request's assertion, until it is verified.
    static ASSERTION: RefCell<Option<Zeroizing<String>>> = const { RefCell::new(None) };
    /// What the assertion decided, once it is.
    static OUTCOME: RefCell<Option<Outcome>> = const { RefCell::new(None) };
    /// Whether the assertion is being decided now (a user write may ask for the current user meanwhile).
    static DECIDING: Cell<bool> = const { Cell::new(false) };
}

fn add_filter(hook: &str, callback: &str, priority: i64) {
    let _ = call(
        "add_filter",
        &[
            Value::Str(hook.to_owned()),
            Value::Str(callback.to_owned()),
            Value::Int(priority),
            Value::Int(1),
        ],
    );
}

/// The request started: nothing a previous request kept carries over; the assertion is taken out of `$_SERVER`
/// before any script runs; the callbacks go on their filters.
pub(crate) fn request_start() {
    request_end();
    let taken = speedyspec_php::eval(
        "speedyspec://admin/member",
        &format!(
            "try {{ return $_SERVER['{ASSERTION_PARAM}'] ?? null; }} finally {{ unset( $_SERVER['{ASSERTION_PARAM}'] ); }}"
        ),
    );
    if let Ok(Value::Str(token)) = taken {
        ASSERTION.with(|a| *a.borrow_mut() = Some(Zeroizing::new(token)));
    }
    let exists = call("function_exists", &[Value::Str("add_filter".into())]);
    if !exists.is_ok_and(|v| truthy(&v)) {
        return;
    }
    add_filter(
        "determine_current_user",
        DETERMINE_CURRENT_USER,
        DETERMINE_PRIORITY,
    );
    add_filter("determine_current_user", DETERMINE_CURRENT_USER, i64::MAX);
    add_filter("rest_authentication_errors", AUTHENTICATION_ERRORS, 90);
    let _ = call(
        "add_action",
        &[
            Value::Str("parse_request".into()),
            Value::Str(ROUTE_GUARD.into()),
            Value::Int(i64::MIN),
            Value::Int(1),
        ],
    );
    let _ = call(
        "add_filter",
        &[
            Value::Str("rest_pre_dispatch".into()),
            Value::Str(REQUEST_GUARD.into()),
            Value::Int(i64::MAX),
            Value::Int(3),
        ],
    );
}

/// The request ended: its assertion and what it decided are forgotten.
pub(crate) fn request_end() {
    ASSERTION.with(|a| *a.borrow_mut() = None);
    OUTCOME.with(|o| *o.borrow_mut() = None);
    DECIDING.with(|d| d.set(false));
}

/// Unix seconds now.
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The 401 of a missing or refused assertion.
fn invalid_assertion() -> Outcome {
    Outcome::Refused(Refusal {
        status: 401,
        code: "ss_admin_invalid_assertion".into(),
        message: "This site accepts only requests the hub has signed for it.".into(),
        area: None,
    })
}

/// What a failure to sign in answers. Only a `LocalUser` error's message reaches the client; every other failure has
/// a fixed one.
fn refused(error: MembersError) -> Outcome {
    Outcome::Refused(match error {
        MembersError::Unavailable { area } => Refusal {
            status: 501,
            code: UNAVAILABLE_CODE.into(),
            message: UNAVAILABLE_MESSAGE.into(),
            area: Some(area),
        },
        MembersError::LocalUser { code, message } => Refusal {
            status: 403,
            code,
            message,
            area: None,
        },
        _ => Refusal {
            status: 500,
            code: "ss_admin_member_failed".into(),
            message: "This site could not sign you in.".into(),
            area: None,
        },
    })
}

/// What the request's assertion decides, decided once; `None` while it is being decided (a re-entrant call from a
/// user write, answered without remembering anything).
fn outcome(container: &Container, auth: &MemberAuth) -> Option<Outcome> {
    if DECIDING.with(Cell::get) {
        return None;
    }
    if let Some(decided) = OUTCOME.with(|o| o.borrow().clone()) {
        return Some(decided);
    }
    DECIDING.with(|d| d.set(true));
    let decided = decide(container, auth);
    DECIDING.with(|d| d.set(false));
    OUTCOME.with(|o| *o.borrow_mut() = Some(decided.clone()));
    Some(decided)
}

fn decide(container: &Container, auth: &MemberAuth) -> Outcome {
    let Some(token) = ASSERTION.with(|a| a.borrow_mut().take()) else {
        return invalid_assertion();
    };
    let Ok(ScopedClaims { claims, scopes }) =
        auth.signer.verify_scoped(&token, &auth.installation, now())
    else {
        return invalid_assertion();
    };
    drop(token);
    let roles = match optional_port::<dyn MemberGrantRoles>(container, MEMBER_GRANT_ROLES) {
        Ok(Some(roles)) => roles,
        _ => return refused(MembersError::Unavailable { area: "users" }),
    };
    match sign_in(roles.as_ref(), &claims, auth.read_only) {
        Ok(signed) if signed.user > 0 => {
            let read_only = auth.read_only || claims.access == AssertedAccess::ReadOnly;
            // A read-write connection serving a read-only grant: its session is locked before anything is served.
            if read_only
                && !auth.read_only
                && let Err(refusal) = lock_session(container)
            {
                return Outcome::Refused(refusal);
            }
            if signed.record_link {
                let _ = call(
                    "header",
                    &[Value::Str(format!("{MEMBER_LINK_HEADER}: {}", signed.user))],
                );
            }
            Outcome::SignedIn {
                user: signed.user,
                read_only,
                blog: claims.blog,
                scopes,
            }
        }
        Ok(_) => refused(MembersError::Storage("no local user id")),
        Err(error) => refused(error),
    }
}

/// Locks the member's database session read-only for the rest of the request (P41): 501 `ss_admin_unavailable` area
/// `database` when no [`ReadOnlySession`] is bound, 503 `ss_admin_database_unavailable` when it could not be locked.
/// Either way the request is refused, never served read-write. The request's end (the engines' reset) unlocks it.
fn lock_session(container: &Container) -> Result<(), Refusal> {
    let Ok(Some(session)) = optional_port::<dyn ReadOnlySession>(container, READ_ONLY_SESSION)
    else {
        return Err(Refusal {
            status: 501,
            code: UNAVAILABLE_CODE.into(),
            message: UNAVAILABLE_MESSAGE.into(),
            area: Some("database"),
        });
    };
    session.lock().map_err(|why| {
        error_log(&format!(
            "ss-admin-api: member session not locked read-only: {why}"
        ));
        Refusal {
            status: 503,
            code: DATABASE_UNAVAILABLE_CODE.into(),
            message: DATABASE_UNAVAILABLE_MESSAGE.into(),
            area: None,
        }
    })
}

/// The code of a request refused because its database session could not be locked read-only (503).
const DATABASE_UNAVAILABLE_CODE: &str = "ss_admin_database_unavailable";
/// The message of [`DATABASE_UNAVAILABLE_CODE`].
const DATABASE_UNAVAILABLE_MESSAGE: &str =
    "This site's database is unavailable. Please try again shortly.";

/// A handler's [`AdminError`] as a refusal: its code, message and status (anything else is a 500).
fn refusal_of(error: AdminError) -> Refusal {
    match error {
        AdminError::Handler {
            code,
            message,
            status,
        } => Refusal {
            status,
            code,
            message,
            area: None,
        },
        _ => Refusal {
            status: 500,
            code: "ss_admin_member_failed".into(),
            message: "This site could not answer.".into(),
            area: None,
        },
    }
}

/// `_ss_admin_member_determine_current_user( $input_user )`: the assertion's local user, or `false`; never the input.
pub(crate) fn determine_current_user(
    container: &Container,
    auth: &MemberAuth,
) -> Result<Value, NativeError> {
    Ok(match outcome(container, auth) {
        Some(Outcome::SignedIn { user, .. }) => Value::Int(user),
        Some(Outcome::Refused(_)) | None => Value::Bool(false),
    })
}

/// A PHP single-quoted string literal.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `_ss_admin_member_authentication_errors( $result )`: the refusal's `WP_Error` whatever came before (only the
/// assertion authenticates), else `true` unless an earlier check answered.
pub(crate) fn authentication_errors(
    container: &Container,
    auth: &MemberAuth,
    args: &[Value],
) -> Result<Value, NativeError> {
    let result = args.first().cloned().unwrap_or(Value::Null);
    match outcome(container, auth) {
        None => Ok(result),
        Some(Outcome::SignedIn { .. }) if truthy(&result) => Ok(result),
        Some(Outcome::SignedIn { .. }) => Ok(Value::Bool(true)),
        Some(Outcome::Refused(refusal)) => wp_error(&refusal),
    }
}

/// `new WP_Error( code, message, array( 'status' => …[, 'area' => …] ) )`.
pub(crate) fn wp_error(refusal: &Refusal) -> Result<Value, NativeError> {
    let data = match refusal.area {
        Some(area) => format!(
            "array( 'status' => {}, 'area' => {} )",
            refusal.status,
            quote(area)
        ),
        None => format!("array( 'status' => {} )", refusal.status),
    };
    let code = format!(
        "return new WP_Error( {}, {}, {data} );",
        quote(&refusal.code),
        quote(&refusal.message)
    );
    speedyspec_php::eval("speedyspec://admin/member", &code)
        .map_err(|e| NativeError::throw("Error", e.to_string()))
}

/// WordPress's 404 for a route it does not have.
fn no_route() -> Refusal {
    Refusal {
        status: 404,
        code: NO_ROUTE_CODE.into(),
        message: NO_ROUTE_MESSAGE.into(),
        area: None,
    }
}

/// Whether `route` (a `rest_route` WordPress parsed, or a matched route) is the admin API's: a path from `/`, in
/// `ss-admin-api/v1` whatever its letter case (WordPress's routes match case-insensitively), with no `.` or `..`
/// segment and no backslash (WordPress resolves neither; refused anyway, as the runtime's path check refuses them).
fn admin_route(route: &Value) -> bool {
    match &*route.read() {
        Value::Str(route) => {
            route.starts_with('/')
                && !route.contains('\\')
                && !route.split('/').any(|s| s == "." || s == "..")
                && in_admin_namespace(route)
        }
        _ => false,
    }
}

/// `_ss_admin_member_route_guard( $wp )` (`parse_request`, first): a `rest_route` outside the admin API, or none,
/// ends the request with WordPress's 404 `rest_no_route` (no body for `HEAD`) before any route or the front end runs.
pub(crate) fn route_guard(args: &[Value]) -> Result<Value, NativeError> {
    let wp = args.first().cloned().unwrap_or(Value::Null);
    let query_vars = prop(&object_vars(&wp)?, "query_vars");
    let route = prop(&object_vars(&query_vars)?, "rest_route");
    if admin_route(&route) {
        return Ok(Value::Null);
    }
    // Fixed text: no JSON escaping is needed.
    let body = format!(
        r#"{{"code":"{NO_ROUTE_CODE}","message":"{NO_ROUTE_MESSAGE}","data":{{"status":404}}}}"#
    );
    let _ = call("http_response_code", &[Value::Int(404)]);
    let _ = call(
        "header",
        &[
            Value::Str("Content-Type: application/json; charset=UTF-8".into()),
            Value::Bool(true),
        ],
    );
    let _ = speedyspec_php::eval(
        "speedyspec://admin/member",
        &format!(
            "if ( 'HEAD' !== ( $_SERVER['REQUEST_METHOD'] ?? '' ) ) {{ echo {}; }}",
            quote(&body)
        ),
    );
    // The request ends here, as `rest_api_loaded()` ends a REST request.
    let _ = speedyspec_php::eval("speedyspec://admin/member", "exit;");
    Err(NativeError::Silent)
}

/// `$object->$method()`.
fn method(object: &Value, name: &str) -> Result<Value, NativeError> {
    call(
        "call_user_func",
        &[Value::Array(vec![
            (Key::Int(0), object.clone()),
            (Key::Int(1), Value::Str(name.to_owned())),
        ])],
    )
}

/// The key `get_mangled_object_vars()` gives `WP_REST_Server`'s protected `$dispatching_requests`.
const DISPATCHING: &str = "\0*\0dispatching_requests";

/// Whether `server` (the `WP_REST_Server` passed to `rest_pre_dispatch`) is dispatching its outermost request: the
/// server puts each request on its `$dispatching_requests` before `rest_pre_dispatch` runs, so the outermost is alone
/// there. Unknown (no server, no such stack) counts as outermost.
fn outermost(server: &Value) -> Result<bool, NativeError> {
    if !matches!(&*server.read(), Value::Opaque(_)) {
        return Ok(true);
    }
    let vars = call("get_mangled_object_vars", std::slice::from_ref(server))?;
    let depth = match &*prop(&object_vars(&vars)?, DISPATCHING).read() {
        Value::Array(items) => items.len(),
        _ => return Ok(true),
    };
    Ok(depth <= 1)
}

/// Whether this request may only read: the member's connection is read-only, or the assertion's access is, or no user
/// is signed in (nothing decided yet counts as read-only).
pub(crate) fn read_only(container: &Container, auth: &MemberAuth) -> bool {
    match outcome(container, auth) {
        Some(Outcome::SignedIn { read_only, .. }) => read_only,
        _ => true,
    }
}

/// The scopes of the API token that authenticated the hub's request, which the assertion carries, once the assertion
/// signed a user in. The member's admin routes hold the request to them as the hub's hold a token request
/// ([`crate::request_token_scopes`]).
///
/// Fails closed: while a request's assertion is not decided yet (read before `rest_authentication_errors`, or during
/// the decision) or once it was refused, the answer is no scope at all (`Some([])`), never "no token". `None` only
/// for a request that brought no assertion, or one that signed in without a token behind it.
pub(crate) fn assertion_token_scopes() -> Option<Vec<TokenScope>> {
    if DECIDING.with(Cell::get) {
        return Some(Vec::new());
    }
    OUTCOME.with(|o| match &*o.borrow() {
        Some(Outcome::SignedIn { scopes, .. }) => scopes.clone(),
        Some(Outcome::Refused(_)) => Some(Vec::new()),
        None if ASSERTION.with(|a| a.borrow().is_some()) => Some(Vec::new()),
        None => None,
    })
}

/// The local user the assertion signed in and the blog it was signed for, once it is decided.
pub(crate) fn signed_in(container: &Container, auth: &MemberAuth) -> Option<(i64, Option<u64>)> {
    match outcome(container, auth) {
        Some(Outcome::SignedIn { user, blog, .. }) => Some((user, blog)),
        _ => None,
    }
}

/// `_ss_admin_member_request_guard( $result, $server, $request )` (`rest_pre_dispatch`, last): 404 `rest_no_route`
/// for the outermost request outside the admin API; the refusal of a refused assertion; 403 `ss_admin_read_only` for
/// a read-only user's write; else `$result` as it came.
pub(crate) fn request_guard(
    container: &Container,
    auth: &MemberAuth,
    args: &[Value],
) -> Result<Value, NativeError> {
    let response = args.first().cloned().unwrap_or(Value::Null);
    let Some(request) = args.get(2) else {
        return Ok(response);
    };
    let server = args.get(1).cloned().unwrap_or(Value::Null);
    if outermost(&server)? && !admin_route(&method(request, "get_route")?) {
        return wp_error(&no_route());
    }
    // A refused assertion (one whose session could not be locked among them) is refused here too, whether or not
    // the server checked authentication before dispatching.
    if let Some(Outcome::Refused(refusal)) = outcome(container, auth) {
        return wp_error(&refusal);
    }
    let verb = text_of(&method(request, "get_method")?);
    if is_write(&verb) && read_only(container, auth) {
        return wp_error(&refusal_of(read_only_refusal()));
    }
    Ok(response)
}

/// The fixed description of a failure to read or write the member's users.
const USERS_FAILED: &str = "the member's users could not be read or written";

/// The member's users through WordPress (Adapter): `UserWrites` for logins, creation and roles; WordPress's
/// functions for user meta, roles and super admins.
pub(crate) struct PhpLocalUsers {
    container: Weak<Container>,
}

impl PhpLocalUsers {
    /// The users area's writes; `Unavailable { area: "users" }` when nothing is bound.
    fn writes(&self) -> Result<Rc<dyn UserWrites>, MembersError> {
        self.container
            .upgrade()
            .and_then(|container| {
                optional_port::<dyn UserWrites>(&container, USER_WRITES)
                    .ok()
                    .flatten()
            })
            .ok_or(MembersError::Unavailable { area: "users" })
    }
}

/// `function( args… )` in PHP; any failure is [`USERS_FAILED`].
fn php(function: &str, args: &[Value]) -> Result<Value, MembersError> {
    call(function, args).map_err(|_| MembersError::Storage(USERS_FAILED))
}

/// A positive user id, from an int or a numeric string.
fn id_of(value: &Value) -> Option<i64> {
    match &*value.read() {
        Value::Int(id) => Some(*id),
        Value::Str(text) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
    .filter(|id| *id > 0)
}

fn text(value: &str) -> PhpValue {
    PhpValue::Str(value.as_bytes().to_vec())
}

fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

/// A new user's password: 32 random bytes as hex, zeroized on drop. Nobody is told it.
fn random_password() -> Result<Zeroizing<String>, MembersError> {
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(bytes.as_mut_slice()).map_err(|_| MembersError::Storage(USERS_FAILED))?;
    let mut password = Zeroizing::new(String::with_capacity(64));
    for byte in bytes.iter() {
        password.push(char::from_digit(u32::from(byte >> 4), 16).unwrap_or('0'));
        password.push(char::from_digit(u32::from(byte & 0x0f), 16).unwrap_or('0'));
    }
    Ok(password)
}

impl LocalUsers for PhpLocalUsers {
    fn by_login(&self, login: &str) -> Result<Option<i64>, MembersError> {
        let found = self
            .writes()?
            .username_exists(&text(login))
            .map_err(|_| MembersError::Storage(USERS_FAILED))?;
        Ok(id_of(&found))
    }

    fn with_meta(&self, meta_key: &str, value: &str) -> Result<Option<i64>, MembersError> {
        let pair = |k: &str, v: Value| (Key::Str(k.to_owned()), v);
        let args = Value::Array(vec![
            pair("meta_key", Value::Str(meta_key.to_owned())),
            pair("meta_value", Value::Str(value.to_owned())),
            pair("fields", Value::Str("ID".into())),
            pair("number", Value::Int(1)),
            pair("orderby", Value::Str("ID".into())),
            pair("order", Value::Str("ASC".into())),
            // Every user of the installation, on a network too.
            pair("blog_id", Value::Int(0)),
            pair("count_total", Value::Bool(false)),
        ]);
        Ok(match php("get_users", &[args])? {
            Value::Array(items) => items.first().and_then(|(_, id)| id_of(id)),
            _ => None,
        })
    }

    fn meta(&self, user: i64, meta_key: &str) -> Result<Option<String>, MembersError> {
        let value = php(
            "get_user_meta",
            &[
                Value::Int(user),
                Value::Str(meta_key.to_owned()),
                Value::Bool(true),
            ],
        )?;
        Ok(Some(text_of(&value)).filter(|v| !v.is_empty()))
    }

    fn set_meta(&self, user: i64, meta_key: &str, value: &str) -> Result<(), MembersError> {
        let updated = php(
            "update_user_meta",
            &[
                Value::Int(user),
                Value::Str(meta_key.to_owned()),
                Value::Str(value.to_owned()),
            ],
        )?;
        // `false` also means the value was already there.
        if truthy(&updated) || self.meta(user, meta_key)?.as_deref() == Some(value) {
            Ok(())
        } else {
            Err(MembersError::Storage(USERS_FAILED))
        }
    }

    fn delete_meta(&self, user: i64, meta_key: &str) -> Result<(), MembersError> {
        php(
            "delete_user_meta",
            &[Value::Int(user), Value::Str(meta_key.to_owned())],
        )?;
        if self.meta(user, meta_key)?.is_none() {
            Ok(())
        } else {
            Err(MembersError::Storage(USERS_FAILED))
        }
    }

    fn create(&self, user: &NewLocalUser) -> Result<i64, MembersError> {
        let writes = self.writes()?;
        let password = random_password()?;
        let mut userdata = PhpValue::Array(vec![
            (key("user_login"), text(&user.login)),
            (key("user_email"), text(&user.email)),
            (key("display_name"), text(&user.display_name)),
            (key("user_pass"), text(&password)),
        ]);
        let inserted = writes.insert_user(&userdata);
        // The password's copy in the userdata is wiped too.
        if let PhpValue::Array(items) = &mut userdata {
            for (_, value) in items.iter_mut() {
                if let PhpValue::Str(bytes) = value {
                    bytes.zeroize();
                }
            }
        }
        match inserted {
            Ok(Ok(id)) if id > 0 => Ok(id),
            Ok(Err(refusal)) if refusal.code == "existing_user_email" => {
                Err(MembersError::LocalUser {
                    code: "ss_admin_no_local_user".into(),
                    message: "A user on this site already has your e-mail address; a super admin can link you to that user.".into(),
                })
            }
            Ok(Err(_)) => Err(MembersError::LocalUser {
                code: "ss_admin_no_local_user".into(),
                message: "Your local user could not be created on this site.".into(),
            }),
            Ok(Ok(_)) | Err(_) => Err(MembersError::Storage(USERS_FAILED)),
        }
    }

    fn role_exists(&self, role: &str) -> Result<bool, MembersError> {
        Ok(truthy(&php("get_role", &[Value::Str(role.to_owned())])?))
    }

    fn set_role(&self, user: i64, role: &str) -> Result<(), MembersError> {
        let userdata = PhpValue::Array(vec![
            (key("ID"), PhpValue::Int(user)),
            (key("role"), text(role)),
        ]);
        match self.writes()?.update_user(&userdata) {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(_)) => Err(MembersError::LocalUser {
                code: "ss_admin_no_local_user".into(),
                message: "Your role could not be set on this site.".into(),
            }),
            Err(_) => Err(MembersError::Storage(USERS_FAILED)),
        }
    }

    fn is_network(&self) -> Result<bool, MembersError> {
        Ok(truthy(&php("is_multisite", &[])?))
    }

    fn is_super_admin(&self, user: i64) -> Result<bool, MembersError> {
        Ok(truthy(&php("is_super_admin", &[Value::Int(user)])?))
    }

    fn grant_super_admin(&self, user: i64) -> Result<bool, MembersError> {
        php("grant_super_admin", &[Value::Int(user)])?;
        if self.is_super_admin(user)? {
            Ok(true)
        } else {
            error_log(SUPER_ADMIN_NOT_GRANTED);
            Ok(false)
        }
    }

    fn revoke_super_admin(&self, user: i64) -> Result<bool, MembersError> {
        php("revoke_super_admin", &[Value::Int(user)])?;
        if self.is_super_admin(user)? {
            error_log(SUPER_ADMIN_KEPT);
            Ok(false)
        } else {
            Ok(true)
        }
    }
}

/// What the log says when the network will not grant super admin the hub grants (a fixed description: no user, no
/// e-mail).
const SUPER_ADMIN_NOT_GRANTED: &str = "speedyspec member: the network would not grant super admin ($super_admins in code); the user is an administrator instead";

/// What the log says when the network will not revoke a super admin the hub granted (a fixed description: no user,
/// no e-mail).
const SUPER_ADMIN_KEPT: &str = "speedyspec member: the network kept a super admin the hub no longer grants (its admin e-mail, or $super_admins in code); the role was applied";

/// Test only: see `auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        ASSERTION.with(|a| *a.borrow_mut() = Some(Zeroizing::new("left.over.token".into())));
        OUTCOME.with(|o| {
            *o.borrow_mut() = Some(Outcome::SignedIn {
                user: 1,
                read_only: false,
                blog: None,
                scopes: Some(Vec::new()),
            });
        });
        DECIDING.with(|d| d.set(true));
    }
    ASSERTION.with(|a| a.borrow().is_none())
        && OUTCOME.with(|o| o.borrow().is_none())
        && !DECIDING.with(Cell::get)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_scopes_fail_closed_until_the_assertion_signs_a_user_in() {
        request_end();
        assert_eq!(
            assertion_token_scopes(),
            None,
            "no assertion: not a member's request"
        );

        // An assertion not decided yet (read too early), or being decided: no scope at all.
        ASSERTION.with(|a| *a.borrow_mut() = Some(Zeroizing::new("a.b.c".into())));
        assert_eq!(assertion_token_scopes(), Some(Vec::new()));
        ASSERTION.with(|a| *a.borrow_mut() = None);
        DECIDING.with(|d| d.set(true));
        assert_eq!(assertion_token_scopes(), Some(Vec::new()));
        DECIDING.with(|d| d.set(false));

        // A refused assertion: no scope at all.
        OUTCOME.with(|o| *o.borrow_mut() = Some(invalid_assertion()));
        assert_eq!(assertion_token_scopes(), Some(Vec::new()));

        // Signed in: the scopes it carries, or none (no token at the hub).
        let signed_in = |scopes: Option<Vec<TokenScope>>| Outcome::SignedIn {
            user: 1,
            read_only: false,
            blog: None,
            scopes,
        };
        OUTCOME.with(|o| *o.borrow_mut() = Some(signed_in(None)));
        assert_eq!(assertion_token_scopes(), None);
        OUTCOME.with(|o| *o.borrow_mut() = Some(signed_in(Some(Vec::new()))));
        assert_eq!(assertion_token_scopes(), Some(Vec::new()));
        request_end();
    }

    fn env(access: Option<&str>) -> Vec<(String, String)> {
        let mut env = vec![
            (
                INSTALLATION_ID_ENV.to_string(),
                "00000000-0000-4000-8000-000000000001".to_string(),
            ),
            (
                HUB_INSTALLATION_ID_ENV.to_string(),
                "00000000-0000-4000-8000-0000000000aa".to_string(),
            ),
            (MEMBER_ASSERTION_KEY_ENV.to_string(), "ab".repeat(32)),
        ];
        if let Some(access) = access {
            env.push((MEMBER_ACCESS_ENV.to_string(), access.to_string()));
        }
        env
    }

    #[test]
    fn a_member_worker_needs_its_ids_and_key() {
        assert!(!auth_from_env(&env(Some("read-write"))).unwrap().read_only());
        for access in [None, Some("read-only"), Some("READ-WRITE"), Some("")] {
            assert!(
                auth_from_env(&env(access)).unwrap().read_only(),
                "{access:?}"
            );
        }
        for missing in [
            INSTALLATION_ID_ENV,
            HUB_INSTALLATION_ID_ENV,
            MEMBER_ASSERTION_KEY_ENV,
        ] {
            let env: Vec<_> = env(None)
                .into_iter()
                .filter(|(k, _)| k != missing)
                .collect();
            let err = auth_from_env(&env).unwrap_err();
            assert!(err.contains(missing), "{err}");
        }
        let mut bad = env(None);
        bad.retain(|(k, _)| k != MEMBER_ASSERTION_KEY_ENV);
        bad.push((MEMBER_ASSERTION_KEY_ENV.to_string(), "zz".repeat(32)));
        let err = auth_from_env(&bad).unwrap_err();
        assert!(
            err.contains(MEMBER_ASSERTION_KEY_ENV) && !err.contains("zz"),
            "{err}"
        );
    }

    #[test]
    fn member_auth_debug_shows_no_key() {
        let auth = auth_from_env(&env(None)).unwrap();
        let debug = format!("{auth:?}");
        assert!(!debug.contains(&"ab".repeat(4)), "{debug}");
        assert!(debug.contains("installation"), "{debug}");
    }

    #[test]
    fn a_new_users_password_is_random_hex() {
        let a = random_password().unwrap();
        let b = random_password().unwrap();
        assert_eq!(a.len(), 64);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(*a, *b);
    }
}
