//! The Rust surfaces of the sessions and sign-in, for the admin API and the other Rust callers:
//! [`NativeAuthentication`] (bound at `AUTHENTICATION`) and [`NativeUserSessions`] (at `USER_SESSIONS`).
//!
//! [`NativeAuthentication`] runs WordPress's own sign-in (the pluggables through their ports) with the response's
//! cookies captured ([`CapturingCookies`]): `sign_on` and `log_out` answer the `Set-Cookie` lines RC2 would send, and
//! send none, so the caller decides where they go. The token never leaves the area: a session is named by its
//! verifier (the token's sha256).
//!
//! Patterns: Facade (one surface over the sign-in's pluggables and rules), Decorator ([`CapturingCookies`] over the
//! port bound at `RESPONSE_COOKIES`).
//!
//! [`CapturingCookies`]: crate::auth_adapters::CapturingCookies

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{Callback, CallbackId, HookApi, HookName, HookValue};
use speedyspec_wp_users::{PropertyReader, cookies, sessions, sign_in};
use speedyspec_wp_users_contracts::{
    AuthFailure, Authentication, Credentials, Redacted, SignedIn, UserError, UserId, UserSessions,
    WpSession,
};

use crate::Shared;
use crate::adapters::{call_method, rust_entry, rust_value};
use crate::auth_native::{authed, define_cookie_constants};
use crate::keys_native::PhpProperties;
use crate::write_adapters::live;

/// The session data key naming the application password a session was made for.
const APPLICATION_PASSWORD: &str = "ss_application_password";

fn shared() -> Result<Rc<Shared>, UserError> {
    crate::shared().map_err(|_| crate::user_native::unavailable())
}

/// The error a failure that isn't WordPress's own answer becomes: its `Display`, never a value.
fn failure(error: UserError) -> AuthFailure {
    AuthFailure {
        code: "speedyspec_sign_in_failed".into(),
        message: error.to_string(),
    }
}

/// A Rust callback added for one call and removed after it, whatever the call answered.
struct Temporary<'a> {
    hooks: &'a dyn HookApi,
    hook: HookName,
    id: &'static str,
    priority: HookValue,
}

impl<'a> Temporary<'a> {
    fn add(
        hooks: &'a dyn HookApi,
        hook: &str,
        id: &'static str,
        accepted: i64,
        run: impl Fn(&[HookValue]) -> HookValue + 'static,
    ) -> Result<Temporary<'a>, UserError> {
        let name = HookName::from(hook);
        let priority = HookValue::Int(i64::MAX);
        hooks
            .add_filter(
                &name,
                Callback::rust(id, move |args: &[HookValue]| Ok(run(args))),
                &priority,
                accepted,
            )
            .map_err(|e| UserError::Hook(e.to_string()))?;
        Ok(Temporary {
            hooks,
            hook: name,
            id,
            priority,
        })
    }
}

impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        let _ = self.hooks.remove_filter(
            &self.hook,
            CallbackId(Some(self.id.to_owned())),
            &self.priority,
        );
    }
}

/// The session the `set_logged_in_cookie` action named: its token and expiration.
type Seen = Rc<RefCell<Option<(Redacted, i64)>>>;

/// What `wp_signon()` answered, the `Set-Cookie` lines it would have sent, and the session it made.
type SignOn = (HookValue, Vec<Redacted>, Option<(Redacted, i64)>);

/// The `Set-Cookie` lines, as text.
fn lines(captured: Vec<Redacted>) -> Vec<String> {
    captured
        .iter()
        .map(|line| String::from_utf8_lossy(line.expose()).into_owned())
        .collect()
}

/// `$user->ID` of a user object the rules answered.
fn user_id(user: &HookValue) -> Result<UserId, UserError> {
    Ok(UserId(to_php_int(&PhpProperties.prop(user, "ID")?)))
}

/// A `WP_Error` the sign-in answered, as the failure: its first code and message.
fn auth_failure(shared: &Shared, error: &HookValue) -> AuthFailure {
    let code = shared
        .error_objects
        .error_code(error)
        .map(|c| String::from_utf8_lossy(&to_php_string(&c)).into_owned())
        .unwrap_or_default();
    let message = live(error)
        .and_then(|e| call_method(&e, "get_error_message", &[]))
        .and_then(|m| rust_value(&m))
        .map(|m| String::from_utf8_lossy(&to_php_string(&m)).into_owned())
        .unwrap_or_default();
    AuthFailure { code, message }
}

/// WordPress's sessions and sign-in for a Rust caller, bound at `AUTHENTICATION`.
pub struct NativeAuthentication;

impl NativeAuthentication {
    /// `wp_signon()` with the cookies captured; the token and expiration `set_logged_in_cookie` named.
    fn signon(&self, shared: &Shared, credentials: &Credentials) -> Result<SignOn, UserError> {
        define_cookie_constants(None)?;
        let seen: Seen = Rc::new(RefCell::new(None));
        let watch = seen.clone();
        let _token = Temporary::add(
            &shared.hooks,
            "set_logged_in_cookie",
            "speedyspec_users_sign_on_session",
            6,
            move |args: &[HookValue]| {
                if let (Some(HookValue::Str(token)), Some(expiration)) = (args.get(5), args.get(2))
                {
                    let expiration = rust_value(expiration).map_or(0, |e| to_php_int(&e));
                    *watch.borrow_mut() =
                        Some((Redacted::new(token.as_bytes().to_vec()), expiration));
                }
                args.first().cloned().unwrap_or(HookValue::Null)
            },
        )?;
        let _quiet = if credentials.cookies {
            None
        } else {
            Some(Temporary::add(
                &shared.hooks,
                "send_auth_cookies",
                "speedyspec_users_sign_on_no_cookies",
                1,
                |_| HookValue::Bool(false),
            )?)
        };
        // Final review M3: the password's copy is wiped when the sign-in is done, as every other copy on the path.
        let fields = cookies::Wiped(HookValue::Array(vec![
            (
                speedyspec_php_ext::Key::Str("user_login".into()),
                HookValue::Str(credentials.login.clone()),
            ),
            (
                speedyspec_php_ext::Key::Str("user_password".into()),
                HookValue::Str(credentials.password.clone()),
            ),
            (
                speedyspec_php_ext::Key::Str("remember".into()),
                HookValue::Bool(credentials.remember),
            ),
        ]));
        let secure = HookValue::Bool(credentials.secure);
        let (answer, captured) = shared
            .response_cookies
            .capturing(|| authed(|_, ports| sign_in::signon(ports, &fields.0, &secure)));
        let answer = answer?;
        let session = seen.borrow_mut().take();
        Ok((answer, captured, session))
    }

    /// The session's id and expiration, as a [`WpSession`].
    fn session(token: &Redacted, expiration: i64) -> WpSession {
        WpSession {
            verifier: sessions::verifier(token),
            expiration,
        }
    }
}

/// Final review M4: the Rust sign-on is a credential sign-on, so an empty login or password never reaches
/// `wp_signon()`, whose `wp_authenticate_cookie` (at 30) would sign in from the request's auth cookie when both are
/// empty. The answer is RC2's without a cookie: `wp_authenticate_username_password()`'s first code
/// (`empty_username`, else `empty_password`) and its message, `empty()` read after `wp_authenticate()`'s
/// `sanitize_user()` and `trim()`.
fn empty_credentials(
    shared: &Shared,
    credentials: &Credentials,
) -> Result<Option<AuthFailure>, UserError> {
    let login = shared
        .formatting
        .sanitize_user(&PhpValue::Str(credentials.login.as_bytes().to_vec()), false)?;
    // PHP's trim() characters; the slice borrows the password, so no copy of it is made.
    let password = credentials
        .password
        .trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\0' | '\x0B'));
    let (code, message) = if is_empty(&login) {
        (
            "empty_username",
            "<strong>Error:</strong> The username field is empty.",
        )
    } else if password.is_empty() || password == "0" {
        (
            "empty_password",
            "<strong>Error:</strong> The password field is empty.",
        )
    } else {
        return Ok(None);
    };
    Ok(Some(AuthFailure {
        code: code.into(),
        message: shared.translator.translate(message, None)?,
    }))
}

impl Authentication for NativeAuthentication {
    fn sign_on(&self, credentials: &Credentials) -> Result<SignedIn, AuthFailure> {
        rust_entry(|| {
            let shared = shared()?;
            if let Some(refused) = empty_credentials(&shared, credentials)? {
                return Ok(Err(refused));
            }
            let (answer, captured, session) = self.signon(&shared, credentials)?;
            if shared.error_objects.is_error(&answer)? {
                return Ok(Err(auth_failure(&shared, &answer)));
            }
            let user = user_id(&answer)?;
            let Some((token, expiration)) = session else {
                return Err(UserError::Hook(
                    "wp_signon() signed in without a session".into(),
                ));
            };
            Ok(Ok(SignedIn {
                user,
                session: Self::session(&token, expiration),
                set_cookies: if credentials.cookies {
                    lines(captured)
                } else {
                    Vec::new()
                },
            }))
        })
        .unwrap_or_else(|error| Err(failure(error)))
    }

    fn application_password_session(
        &self,
        user: UserId,
        uuid: &str,
    ) -> Result<SignedIn, AuthFailure> {
        rust_entry(|| {
            let shared = shared()?;
            let uuid_value = uuid.to_owned();
            let _attach = Temporary::add(
                &shared.hooks,
                "attach_session_information",
                "speedyspec_users_application_password_session",
                2,
                move |args: &[HookValue]| {
                    let mut session = match args.first() {
                        Some(HookValue::Array(items)) => items.clone(),
                        _ => Vec::new(),
                    };
                    session.push((
                        speedyspec_php_ext::Key::Str(APPLICATION_PASSWORD.into()),
                        HookValue::Str(uuid_value.clone()),
                    ));
                    HookValue::Array(session)
                },
            )?;
            authed(|_, ports| {
                let seconds = seconds(ports.clock.microtime()?)?;
                let lifetime = ports
                    .hooks
                    .apply_filters(
                        &HookName::from("auth_cookie_expiration"),
                        HookValue::Int(2 * cookies::DAY_IN_SECONDS),
                        vec![HookValue::Int(user.0), HookValue::Bool(false)],
                    )
                    .map_err(|e| UserError::Hook(e.to_string()))?;
                let lifetime = to_php_int(&rust_value(&lifetime)?);
                let expiration = seconds.saturating_add(lifetime);
                let token =
                    sessions::create(ports, &PhpValue::Int(user.0), &PhpValue::Int(expiration))?;
                Ok(SignedIn {
                    user,
                    session: Self::session(&token, expiration),
                    set_cookies: Vec::new(),
                })
            })
        })
        .map_err(failure)
    }

    fn session_active(&self, user: UserId, verifier: &str) -> Result<bool, UserError> {
        rust_entry(|| {
            let shared = shared()?;
            // The store the session was made in: the class `session_token_manager` names (I1).
            let session = authed(|_, ports| {
                sessions::with_store(ports, |store| store.get_session(user, verifier))
            })?;
            let Some(session) = session else {
                return Ok(false);
            };
            if is_empty(&session) {
                return Ok(false);
            }
            let uuid = match &session {
                PhpValue::Array(items) => items
                    .iter()
                    .find(|(k, _)| *k == PhpKey::Str(APPLICATION_PASSWORD.as_bytes().to_vec()))
                    .map(|(_, v)| v.clone()),
                _ => None,
            };
            match uuid {
                // Owner decision 3: without WordPress's application passwords, the lookup finds nothing.
                Some(uuid) => shared
                    .app_passwords
                    .exists(user, &String::from_utf8_lossy(&to_php_string(&uuid))),
                None => Ok(true),
            }
        })
    }

    fn end_session(&self, user: UserId, verifier: &str) -> Result<(), UserError> {
        authed(|_, ports| {
            sessions::with_store(ports, |store| store.update_session(user, verifier, None))
        })
    }

    fn log_out(&self, user: UserId) -> Result<Vec<String>, UserError> {
        rust_entry(|| {
            let shared = shared()?;
            define_cookie_constants(None)?;
            shared
                .setter
                .wp_set_current_user(&HookValue::Int(user.0), &HookValue::Str(String::new()))?;
            let (answer, captured) = shared.response_cookies.capturing(|| shared.logout.logout());
            answer?;
            Ok(lines(captured))
        })
    }

    fn validate_logged_in(&self, cookie_value: &str) -> Option<UserId> {
        let answer = rust_entry(|| {
            define_cookie_constants(None)?;
            shared()?.validator.validate(
                &HookValue::Str(cookie_value.to_owned()),
                &HookValue::Str("logged_in".into()),
            )
        });
        match answer {
            Ok(id @ PhpValue::Int(_)) if to_php_int(&id) > 0 => Some(UserId(to_php_int(&id))),
            _ => None,
        }
    }

    fn logged_in_cookie_name(&self) -> String {
        rust_entry(|| {
            define_cookie_constants(None)?;
            Ok(shared()?
                .constants
                .value("LOGGED_IN_COOKIE")?
                .map(|v| String::from_utf8_lossy(&to_php_string(&v)).into_owned())
                .unwrap_or_default())
        })
        .unwrap_or_default()
    }
}

/// The seconds of a `microtime()` answer.
fn seconds(micro: Vec<u8>) -> Result<i64, UserError> {
    String::from_utf8_lossy(&micro)
        .split(' ')
        .nth(1)
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| UserError::Hook("microtime() answered no readable seconds".into()))
}

/// A user's sessions by verifier, for the admin's sessions screens, bound at `USER_SESSIONS`: through the store
/// `WP_Session_Tokens::get_instance()` answers (the class `session_token_manager` names), where the sessions were made.
pub struct NativeUserSessions;

impl UserSessions for NativeUserSessions {
    /// `destroy_others()`: the others when the kept session exists, else every one.
    fn destroy_others(&self, user: UserId, keep: &str) -> Result<(), UserError> {
        authed(|_, ports| {
            sessions::with_store(ports, |store| match store.get_session(user, keep)? {
                Some(session) if !is_empty(&session) => store.destroy_other_sessions(user, keep),
                _ => store.destroy_all_sessions(user),
            })
        })
    }

    fn destroy_all(&self, user: UserId) -> Result<(), UserError> {
        authed(|_, ports| sessions::with_store(ports, |store| store.destroy_all_sessions(user)))
    }
}
