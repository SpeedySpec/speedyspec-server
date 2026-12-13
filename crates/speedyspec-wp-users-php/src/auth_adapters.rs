//! The sessions' and sign-in's ports to code the users port doesn't own, as PHP adapters, and [`Resolved`] for each
//! sign-in port:
//!
//! - [`PhpResponseCookies`]: PHP's own `setcookie()`, bound at `RESPONSE_COOKIES`; [`CapturingCookies`] decorates
//!   it, keeping the lines instead of sending them while [`crate::NativeAuthentication`] runs;
//! - [`PhpApplicationPasswordLookup`]: `WP_Application_Passwords::get_user_application_password()`, bound at
//!   `APPLICATION_PASSWORD_LOOKUP`; without the class, nothing is found (owner decision 3: fail closed);
//! - [`NativeSessionManager`]: `WP_User_Meta_Session_Tokens`' storage over the metadata API, bound at
//!   `SESSION_MANAGER`, on the same clock as the rules;
//! - [`PhpSessionManagers`]: the store of another `session_token_manager` class, PHP's own instance of it, whose
//!   storage methods PHP dispatches (Abstract Factory);
//! - [`PhpSignInSteps`]: the PHP object model's calls the sign-in rules make (Gateway);
//! - [`PhpProfiles`]: `get_user_option()`, which `auth_redirect()` reads `use_ssl` through.
//!
//! None of them logs what it is given: a cookie, a token or a session's verifier never reaches a log line.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_hooks_contracts::{Callback, HookError, HookValue};
use speedyspec_wp_users::{SessionManagers, SignInSteps, UserMetaSessions, set_cookie_line};
use speedyspec_wp_users_contracts::{
    ApplicationPasswordLookup, AuthCookieClearer, AuthCookieGenerator, AuthCookieParser,
    AuthCookieSetter, AuthCookieValidator, AuthFailure, AuthRedirect, Authentication,
    Authenticator, Credentials, Logout, Redacted, ResponseCookies, SessionManager, SetCookie,
    SignedIn, UserError, UserId, UserProfiles, UserSessions,
};

use crate::adapters::{
    Resolved, call_helper, call_php, exists, not_parked, php_value, rust_value, truthy,
};
use crate::codec::string;
use crate::write_adapters::live;

fn word(text: &str) -> Value {
    Value::Str(text.into())
}

/// `args` as a PHP list.
fn list(args: Vec<Value>) -> Value {
    Value::Array(
        args.into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

// ----- setcookie()

/// PHP's own `setcookie()`, with the seven arguments RC2 passes: the line goes to `headers_list()`.
pub struct PhpResponseCookies;

impl ResponseCookies for PhpResponseCookies {
    fn set(&self, cookie: &SetCookie) -> Result<(), UserError> {
        call_php(
            "setcookie",
            &[
                string(&cookie.name),
                string(&cookie.value),
                Value::Int(cookie.expires),
                string(&cookie.path),
                string(&cookie.domain),
                Value::Bool(cookie.secure),
                Value::Bool(cookie.httponly),
            ],
        )
        .map(|_| ())
    }
}

/// The real clock's seconds, as PHP's `setcookie()` counts `Max-Age` (carry-over 7: never a test's frozen clock).
fn real_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// The cookies the rules set (Decorator): sent through the port bound at `RESPONSE_COOKIES`, or, while a capture is
/// open, kept as the `Set-Cookie` lines PHP would write ([`set_cookie_line::format`]) and never sent.
pub struct CapturingCookies {
    inner: Rc<dyn ResponseCookies>,
    capture: RefCell<Option<Vec<Redacted>>>,
}

impl CapturingCookies {
    pub(crate) fn new(inner: Rc<dyn ResponseCookies>) -> CapturingCookies {
        CapturingCookies {
            inner,
            capture: RefCell::new(None),
        }
    }

    /// Runs `body` with a capture open: every cookie set meanwhile is a line in the answer, none sent. A capture
    /// already open (a nested call) is kept for the outer call.
    pub(crate) fn capturing<T>(&self, body: impl FnOnce() -> T) -> (T, Vec<Redacted>) {
        let outer = self.capture.replace(Some(Vec::new()));
        let answer = body();
        let lines = self.capture.replace(outer).unwrap_or_default();
        (answer, lines)
    }

    /// Forgets an open capture, at the end of a request.
    pub(crate) fn reset(&self) {
        self.capture.replace(None);
    }
}

impl ResponseCookies for CapturingCookies {
    fn set(&self, cookie: &SetCookie) -> Result<(), UserError> {
        if let Some(lines) = self.capture.borrow_mut().as_mut() {
            lines.push(set_cookie_line::format(cookie, real_now()));
            return Ok(());
        }
        self.inner.set(cookie)
    }
}

// ----- Application passwords

/// `WP_Application_Passwords::get_user_application_password( $user_id, $uuid )`: whether the user still has it.
/// Without the class (owner decision 3) nothing is found, so an application password's session fails closed.
pub struct PhpApplicationPasswordLookup;

impl ApplicationPasswordLookup for PhpApplicationPasswordLookup {
    fn exists(&self, user: UserId, uuid: &str) -> Result<bool, UserError> {
        not_parked()?;
        let declared = call_php(
            "class_exists",
            &[word("WP_Application_Passwords"), Value::Bool(false)],
        )?;
        if !truthy(&declared) {
            return Ok(false);
        }
        let found = call_php(
            "WP_Application_Passwords::get_user_application_password",
            &[Value::Int(user.0), word(uuid)],
        )?;
        Ok(truthy(&found))
    }
}

// ----- Session stores

/// `WP_User_Meta_Session_Tokens`' storage, bound at `SESSION_MANAGER`: the rules' [`UserMetaSessions`] over the area's
/// metadata API and its clock (carry-over 3: the clock the rules read `time()` from), made for each call.
pub struct NativeSessionManager;

fn with_store<T>(
    body: impl FnOnce(&UserMetaSessions) -> Result<T, UserError>,
) -> Result<T, UserError> {
    let shared = crate::shared().map_err(|_| crate::user_native::unavailable())?;
    let store = UserMetaSessions::new(&shared.metadata, shared.clock.as_ref());
    body(&store)
}

impl SessionManager for NativeSessionManager {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        with_store(|s| s.get_sessions(user))
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        with_store(|s| s.get_session(user, verifier))
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        with_store(|s| s.update_session(user, verifier, session))
    }

    fn destroy_other_sessions(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        with_store(|s| s.destroy_other_sessions(user, verifier))
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        with_store(|s| s.destroy_all_sessions(user))
    }

    fn drop_sessions(&self) -> Result<(), UserError> {
        with_store(|s| s.drop_sessions())
    }
}

/// Another `session_token_manager` class's store: for each call, PHP's `new $class( $user_id )` (from inside
/// `WP_Session_Tokens`, whose constructor is protected), then the storage method through PHP dispatch, so the
/// subclass's own code runs.
pub struct PhpSessionManager {
    class: Vec<u8>,
}

impl PhpSessionManager {
    fn instance(&self, user: UserId) -> Result<Value, UserError> {
        let made = call_helper(
            "session_manager",
            &[string(&self.class), Value::Int(user.0)],
        )?;
        if matches!(made, Value::Null) {
            return Err(UserError::Hook(
                "the session_token_manager class can no longer be made".into(),
            ));
        }
        Ok(made)
    }

    fn run(&self, user: UserId, method: &str, args: Vec<Value>) -> Result<PhpValue, UserError> {
        let object = self.instance(user)?;
        rust_value(&call_helper(
            "call_in",
            &[object, word(method), list(args)],
        )?)
    }
}

impl SessionManager for PhpSessionManager {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        self.run(user, "get_sessions", Vec::new())
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        Ok(match self.run(user, "get_session", vec![word(verifier)])? {
            PhpValue::Null => None,
            other => Some(other),
        })
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        let session = match session {
            Some(session) => php_value(&session)?,
            None => Value::Null,
        };
        self.run(user, "update_session", vec![word(verifier), session])
            .map(|_| ())
    }

    fn destroy_other_sessions(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.run(user, "destroy_other_sessions", vec![word(verifier)])
            .map(|_| ())
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        self.run(user, "destroy_all_sessions", Vec::new())
            .map(|_| ())
    }

    /// `call_user_func( array( $class, 'drop_sessions' ) )`.
    fn drop_sessions(&self) -> Result<(), UserError> {
        let callable = Value::Array(vec![
            (Key::Int(0), string(&self.class)),
            (Key::Int(1), word("drop_sessions")),
        ]);
        call_php("call_user_func", &[callable]).map(|_| ())
    }
}

/// The stores of the classes PHP can make: a name that is a `WP_Session_Tokens` subclass PHP knows. Anything else
/// is `None`, and the rules fail closed.
pub struct PhpSessionManagers;

impl SessionManagers for PhpSessionManagers {
    fn named(&self, class: &[u8]) -> Result<Option<Box<dyn SessionManager + '_>>, UserError> {
        let known = call_helper("session_class", &[string(class)])?;
        Ok(truthy(&known).then(|| {
            Box::new(PhpSessionManager {
                class: class.to_vec(),
            }) as Box<dyn SessionManager>
        }))
    }
}

// ----- The PHP object model

/// The sign-in rules' calls into PHP's object model (Gateway), each the RC2 call it stands for.
pub struct PhpSignInSteps;

/// A PHP function, by name, as a hook callback: its id is the name, as `add_filter()` registers a string callable,
/// so `has_filter()` and `remove_filter()` find it.
fn named_callback(function: &str) -> Callback {
    let name = function.to_owned();
    Callback::Foreign {
        value: Value::Str(name.clone()),
        id: Some(name.clone()),
        run: Rc::new(move |args: &[HookValue]| {
            speedyspec_php::call_catching(&Value::Str(name.clone()), args)
                .map(|v| v.read().into_owned())
                .map_err(|failure| HookError {
                    message: format!("{name}() failed"),
                    payload: failure
                        .exception
                        .map(|e| Rc::new(e) as Rc<dyn std::any::Any>),
                })
        }),
    }
}

impl SignInSteps for PhpSignInSteps {
    fn authenticate_action(
        &self,
        login: &PhpValue,
        password: &PhpValue,
    ) -> Result<(PhpValue, PhpValue), UserError> {
        let answer = rust_value(&call_helper(
            "authenticate_action",
            &[php_value(login)?, php_value(password)?],
        )?)?;
        match answer {
            PhpValue::Array(mut items) if items.len() == 2 => {
                let password = items.pop().map(|(_, v)| v).unwrap_or(PhpValue::Null);
                let login = items.pop().map(|(_, v)| v).unwrap_or(PhpValue::Null);
                Ok((login, password))
            }
            _ => Err(UserError::Hook(
                "the wp_authenticate action's values could not be read back".into(),
            )),
        }
    }

    fn callback(&self, function: &str) -> Callback {
        named_callback(function)
    }

    fn is_user(&self, value: &HookValue) -> Result<bool, UserError> {
        Ok(truthy(&call_helper("is_wp_user", &[live(value)?])?))
    }

    fn new_user(&self, id: &HookValue) -> Result<HookValue, UserError> {
        let user = call_helper("new_user", &[live(id)?])?;
        Ok(speedyspec_php_serialize::to_hook_value(&rust_value(&user)?))
    }

    fn set_prop(
        &self,
        user: &HookValue,
        name: &str,
        value: &PhpValue,
    ) -> Result<HookValue, UserError> {
        let object = live(user)?;
        call_helper("set_prop", &[object, word(name), php_value(value)?])?;
        Ok(user.clone())
    }

    fn undefined_key(&self, key: &str) -> Result<(), UserError> {
        crate::keys_native::raise_engine_error(2, format!("Undefined array key \"{key}\""))
    }
}

// ----- get_user_option()

/// `get_user_option()`, which the sign-in rules read `use_ssl` through. Only that method is the sign-in's: the
/// profile reads the contracts' other methods stand for are another phase's, so each answers an error.
pub struct PhpProfiles;

fn not_here(what: &str) -> UserError {
    UserError::Hook(format!("{what} is not part of the sign-in's profile reads"))
}

impl UserProfiles for PhpProfiles {
    fn user_locale(&self, _user: UserId) -> Result<String, UserError> {
        Err(not_here("user_locale"))
    }

    fn avatar_url(&self, _user: UserId) -> Result<String, UserError> {
        Err(not_here("avatar_url"))
    }

    fn user_setting(&self, _user: UserId, _name: &str) -> Result<Option<String>, UserError> {
        Err(not_here("user_setting"))
    }

    fn set_user_setting(
        &self,
        _user: UserId,
        _name: &str,
        _value: Option<&str>,
    ) -> Result<bool, UserError> {
        Err(not_here("set_user_setting"))
    }

    fn user_option(&self, option: &str, user: &PhpValue) -> Result<PhpValue, UserError> {
        not_parked()?;
        if !exists("get_user_option") {
            return Ok(PhpValue::Bool(false));
        }
        rust_value(&call_php(
            "get_user_option",
            &[word(option), php_value(user)?],
        )?)
    }
}

// ----- Resolved, for each sign-in port

impl Authenticator for Resolved<dyn Authenticator> {
    fn authenticate(
        &self,
        username: &HookValue,
        password: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.port().authenticate(username, password)
    }
}

impl Logout for Resolved<dyn Logout> {
    fn logout(&self) -> Result<(), UserError> {
        self.port().logout()
    }
}

impl AuthCookieValidator for Resolved<dyn AuthCookieValidator> {
    fn validate(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        self.port().validate(cookie, scheme)
    }
}

impl AuthCookieGenerator for Resolved<dyn AuthCookieGenerator> {
    fn generate(
        &self,
        user_id: &HookValue,
        expiration: &HookValue,
        scheme: &HookValue,
        token: &HookValue,
    ) -> Result<PhpValue, UserError> {
        self.port().generate(user_id, expiration, scheme, token)
    }
}

impl AuthCookieParser for Resolved<dyn AuthCookieParser> {
    fn parse(&self, cookie: &HookValue, scheme: &HookValue) -> Result<PhpValue, UserError> {
        self.port().parse(cookie, scheme)
    }
}

impl AuthCookieSetter for Resolved<dyn AuthCookieSetter> {
    fn set(
        &self,
        user_id: &HookValue,
        remember: &HookValue,
        secure: &HookValue,
        token: &HookValue,
    ) -> Result<(), UserError> {
        self.port().set(user_id, remember, secure, token)
    }
}

impl AuthCookieClearer for Resolved<dyn AuthCookieClearer> {
    fn clear(&self) -> Result<(), UserError> {
        self.port().clear()
    }
}

impl AuthRedirect for Resolved<dyn AuthRedirect> {
    fn auth_redirect(&self) -> Result<(), UserError> {
        self.port().auth_redirect()
    }
}

impl ResponseCookies for Resolved<dyn ResponseCookies> {
    fn set(&self, cookie: &SetCookie) -> Result<(), UserError> {
        self.port().set(cookie)
    }
}

impl ApplicationPasswordLookup for Resolved<dyn ApplicationPasswordLookup> {
    fn exists(&self, user: UserId, uuid: &str) -> Result<bool, UserError> {
        self.port().exists(user, uuid)
    }
}

impl SessionManager for Resolved<dyn SessionManager> {
    fn get_sessions(&self, user: UserId) -> Result<PhpValue, UserError> {
        self.port().get_sessions(user)
    }

    fn get_session(&self, user: UserId, verifier: &str) -> Result<Option<PhpValue>, UserError> {
        self.port().get_session(user, verifier)
    }

    fn update_session(
        &self,
        user: UserId,
        verifier: &str,
        session: Option<PhpValue>,
    ) -> Result<(), UserError> {
        self.port().update_session(user, verifier, session)
    }

    fn destroy_other_sessions(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.port().destroy_other_sessions(user, verifier)
    }

    fn destroy_all_sessions(&self, user: UserId) -> Result<(), UserError> {
        self.port().destroy_all_sessions(user)
    }

    fn drop_sessions(&self) -> Result<(), UserError> {
        self.port().drop_sessions()
    }
}

impl Authentication for Resolved<dyn Authentication> {
    fn sign_on(&self, credentials: &Credentials) -> Result<SignedIn, AuthFailure> {
        self.port().sign_on(credentials)
    }

    fn application_password_session(
        &self,
        user: UserId,
        uuid: &str,
    ) -> Result<SignedIn, AuthFailure> {
        self.port().application_password_session(user, uuid)
    }

    fn session_active(&self, user: UserId, verifier: &str) -> Result<bool, UserError> {
        self.port().session_active(user, verifier)
    }

    fn end_session(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        self.port().end_session(user, verifier)
    }

    fn log_out(&self, user: UserId) -> Result<Vec<String>, UserError> {
        self.port().log_out(user)
    }

    fn validate_logged_in(&self, cookie_value: &str) -> Option<UserId> {
        self.port().validate_logged_in(cookie_value)
    }

    fn logged_in_cookie_name(&self) -> String {
        self.port().logged_in_cookie_name()
    }
}

impl UserSessions for Resolved<dyn UserSessions> {
    fn destroy_others(&self, user: UserId, keep: &str) -> Result<(), UserError> {
        self.port().destroy_others(user, keep)
    }

    fn destroy_all(&self, user: UserId) -> Result<(), UserError> {
        self.port().destroy_all(user)
    }
}
