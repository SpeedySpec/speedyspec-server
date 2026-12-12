//! The native functions `sessions.php` calls (`SpeedySpec\WpUsers\Native\session_*` and `meta_sessions_*`):
//! `WP_Session_Tokens`' final methods and `WP_User_Meta_Session_Tokens`' storage (WordPress 7.2-RC2).
//!
//! Each takes `$this` where RC2's method reads it, and reaches `$this`'s other methods through PHP dispatch
//! ([`call_in`]), so a `session_token_manager` subclass's storage runs. The rules are the Rust ones
//! (`speedyspec-wp-users`'s sessions): the verifier, `create()`'s session and token, `prepare_session()`,
//! `is_still_valid()`, and `WP_User_Meta_Session_Tokens`' read over the metadata API. No token or verifier is logged or
//! put in an error.
//!
//! While another store is bound at `SESSION_MANAGER` (final review I1), WordPress's own `WP_User_Meta_Session_Tokens`
//! keeps its sessions there, through the bound port, as the Rust rules do: so `wp_get_all_sessions()`,
//! `wp_destroy_other_sessions()`, `wp_destroy_all_sessions()` and `destroy_all_for_all_users()` revoke what the
//! sign-in made. With the default binding nothing diverts: the class keeps RC2's path over the metadata API, so every
//! meta hook RC2 fires still fires, in RC2's order.

use std::rc::Rc;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users::{UserMetaSessions, sessions};
use speedyspec_wp_users_contracts::{Redacted, SessionManager, UserError};

use crate::native::{Native, R, a, back, call_helper, call_in, call_php, port_error, rust, word};

/// `$this->user_id`.
fn user_of(this: &Value) -> Result<PhpValue, NativeError> {
    rust(&call_helper("session_user_id", std::slice::from_ref(this))?)
}

/// `$this->hash_token( $token )`: the verifier.
fn verifier_of(token: &Value) -> Result<String, NativeError> {
    let token = Redacted::new(to_php_string(&rust(token)?));
    Ok(sessions::verifier(&token))
}

/// `time()` from the area's clock: the clock the rules read.
fn now() -> Result<i64, UserError> {
    let shared = crate::shared().map_err(|_| crate::user_native::unavailable())?;
    let micro = shared.clock.microtime()?;
    String::from_utf8_lossy(&micro)
        .split(' ')
        .nth(1)
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| UserError::Hook("microtime() answered no readable seconds".into()))
}

/// `hash_token( $token )`.
fn session_hash_token(args: &[Value]) -> R {
    Ok(word(&verifier_of(&a(args, 0))?))
}

/// `get( $token )`: `$this->get_session( $this->hash_token( $token ) )`.
fn session_get(args: &[Value]) -> R {
    let verifier = verifier_of(&a(args, 1))?;
    call_in(&a(args, 0), "get_session", vec![word(&verifier)])
}

/// `verify( $token )`: `(bool) $this->get_session( … )`.
fn session_verify(args: &[Value]) -> R {
    let session = session_get(args)?;
    Ok(Value::Bool(!is_empty(&rust(&session)?)))
}

/// `create( $expiration )`: the rules' session and token ([`sessions::new_session`]), then `$this->update( $token,
/// $session )`, which is `update_session( $verifier, $session )`. Answers the token.
fn session_create(args: &[Value]) -> R {
    let this = a(args, 0);
    let user = user_of(&this)?;
    let expiration = rust(&a(args, 1))?;
    let (token, session) =
        crate::auth_native::authed(|_, ports| sessions::new_session(ports, &user, &expiration))
            .map_err(port_error)?;
    let verifier = sessions::verifier(&token);
    call_in(
        &this,
        "update_session",
        vec![word(&verifier), back(session.value())?],
    )?;
    Ok(Value::Str(
        String::from_utf8_lossy(token.expose()).into_owned(),
    ))
}

/// `update( $token, $session )`.
fn session_update(args: &[Value]) -> R {
    let verifier = verifier_of(&a(args, 1))?;
    call_in(
        &a(args, 0),
        "update_session",
        vec![word(&verifier), a(args, 2)],
    )?;
    Ok(Value::Null)
}

/// `destroy( $token )`: `update_session( $verifier, null )`.
fn session_destroy(args: &[Value]) -> R {
    let verifier = verifier_of(&a(args, 1))?;
    call_in(
        &a(args, 0),
        "update_session",
        vec![word(&verifier), Value::Null],
    )?;
    Ok(Value::Null)
}

/// `destroy_others( $token_to_keep )`: the others when the session exists, else every one.
fn session_destroy_others(args: &[Value]) -> R {
    let this = a(args, 0);
    let verifier = verifier_of(&a(args, 1))?;
    let session = call_in(&this, "get_session", vec![word(&verifier)])?;
    if is_empty(&rust(&session)?) {
        call_in(&this, "destroy_all_sessions", Vec::new())?;
    } else {
        call_in(&this, "destroy_other_sessions", vec![word(&verifier)])?;
    }
    Ok(Value::Null)
}

/// `is_still_valid( $session )`: `$session['expiration'] >= time()`.
fn session_is_still_valid(args: &[Value]) -> R {
    let session = match rust(&a(args, 0))? {
        array @ PhpValue::Array(_) => sessions::prepare(array),
        _ => sessions::prepare(PhpValue::Array(Vec::new())),
    };
    let now = now().map_err(port_error)?;
    Ok(Value::Bool(sessions::is_still_valid(&session, now)))
}

/// `destroy_all()`.
fn session_destroy_all(args: &[Value]) -> R {
    call_in(&a(args, 0), "destroy_all_sessions", Vec::new())?;
    Ok(Value::Null)
}

/// `destroy_all_for_all_users()`: `call_user_func( array( $manager, 'drop_sessions' ) )` for the class
/// `session_token_manager` names.
fn session_destroy_all_for_all_users(_args: &[Value]) -> R {
    let manager = call_php(
        "apply_filters",
        &[
            word("session_token_manager"),
            word(sessions::USER_META_SESSION_TOKENS),
        ],
    )?;
    let callable = Value::Array(vec![
        (Key::Int(0), manager),
        (Key::Int(1), word("drop_sessions")),
    ]);
    call_php("call_user_func", &[callable])?;
    Ok(Value::Null)
}

/// `get_all()`: `array_values( $this->get_sessions() )`.
fn session_get_all(args: &[Value]) -> R {
    let sessions = call_in(&a(args, 0), "get_sessions", Vec::new())?;
    call_php("array_values", &[sessions])
}

// ----- WP_User_Meta_Session_Tokens

/// Whether `$this` is WordPress's own class, whose storage is the rules' [`UserMetaSessions`] exactly.
fn is_meta_class(this: &Value) -> Result<bool, NativeError> {
    let class = rust(&call_php("get_class", std::slice::from_ref(this))?)?;
    Ok(to_php_string(&class).eq_ignore_ascii_case(sessions::USER_META_SESSION_TOKENS.as_bytes()))
}

/// The store bound at `SESSION_MANAGER` when it is not the default one, the store WordPress's own class diverts to;
/// `None` with the default binding (RC2's path over the metadata API) or for a subclass (its own code runs).
fn diverted(this: Option<&Value>) -> Result<Option<Rc<dyn SessionManager>>, NativeError> {
    let shared = crate::shared()?;
    if shared.session_manager.is_fallback() {
        return Ok(None);
    }
    if let Some(this) = this
        && !is_meta_class(this)?
    {
        return Ok(None);
    }
    Ok(Some(shared.session_manager.port()))
}

/// A verifier as the store's key: the string PHP's array key is made from.
fn verifier_text(verifier: &PhpValue) -> String {
    String::from_utf8_lossy(&to_php_string(verifier)).into_owned()
}

/// `get_sessions()`: the stored sessions, each through `prepare_session()`, the valid ones. WordPress's own class reads
/// through the rules' store (or the store bound at `SESSION_MANAGER`); a subclass's `prepare_session()` runs through
/// PHP dispatch.
fn meta_sessions_get_sessions(args: &[Value]) -> R {
    let this = a(args, 0);
    let user = sessions::user_id(&user_of(&this)?);
    if let Some(store) = diverted(Some(&this))? {
        let value = store.get_sessions(user).map_err(port_error)?;
        return back(&value);
    }
    if is_meta_class(&this)? {
        let shared = crate::shared()?;
        let store = UserMetaSessions::new(&shared.metadata, shared.clock.as_ref());
        let value = crate::adapters::rust_entry(|| store.get_sessions(user)).map_err(port_error)?;
        return back(&value);
    }
    let stored = rust(&call_php(
        "get_user_meta",
        &[
            Value::Int(user.0),
            word(sessions::SESSION_TOKENS),
            Value::Bool(true),
        ],
    )?)?;
    let PhpValue::Array(items) = stored else {
        return Ok(Value::Array(Vec::new()));
    };
    let now = now().map_err(port_error)?;
    let mut kept = Vec::new();
    for (key, session) in items {
        let prepared = rust(&call_in(&this, "prepare_session", vec![back(&session)?])?)?;
        let valid = match &prepared {
            PhpValue::Array(_) => {
                sessions::is_still_valid(&sessions::prepare(prepared.clone()), now)
            }
            _ => false,
        };
        if valid {
            kept.push((key, prepared));
        }
    }
    back(&PhpValue::Array(kept))
}

/// `prepare_session( $session )`.
fn meta_sessions_prepare_session(args: &[Value]) -> R {
    back(sessions::prepare(rust(&a(args, 0))?).value())
}

/// `$sessions[ $verifier ]`'s key, as PHP makes an array key of a string or an int.
fn key_of(verifier: &PhpValue) -> PhpKey {
    match verifier {
        PhpValue::Int(i) => PhpKey::Int(*i),
        other => {
            let text = to_php_string(other);
            let canonical = std::str::from_utf8(&text)
                .ok()
                .and_then(|s| s.parse::<i64>().ok().filter(|i| i.to_string() == s));
            match canonical {
                Some(i) => PhpKey::Int(i),
                None => PhpKey::Str(text),
            }
        }
    }
}

/// `$this->get_sessions()` as the array it answers.
fn sessions_of(this: &Value) -> Result<Vec<(PhpKey, PhpValue)>, NativeError> {
    Ok(match rust(&call_in(this, "get_sessions", Vec::new())?)? {
        PhpValue::Array(items) => items,
        _ => Vec::new(),
    })
}

/// `get_session( $verifier )`: `$sessions[ $verifier ] ?? null`.
fn meta_sessions_get_session(args: &[Value]) -> R {
    let this = a(args, 0);
    if let Some(store) = diverted(Some(&this))? {
        let user = sessions::user_id(&user_of(&this)?);
        let verifier = verifier_text(&rust(&a(args, 1))?);
        let found = store.get_session(user, &verifier).map_err(port_error)?;
        return back(&found.unwrap_or(PhpValue::Null));
    }
    let key = key_of(&rust(&a(args, 1))?);
    let found = sessions_of(&this)?
        .into_iter()
        .find(|(k, _)| *k == key)
        .map_or(PhpValue::Null, |(_, v)| v);
    back(&found)
}

/// `update_session( $verifier, $session )`: set when truthy, else unset, then `update_sessions()`.
fn meta_sessions_update_session(args: &[Value]) -> R {
    let this = a(args, 0);
    let verifier = rust(&a(args, 1))?;
    let session = rust(&a(args, 2))?;
    if let Some(store) = diverted(Some(&this))? {
        let user = sessions::user_id(&user_of(&this)?);
        let session = (!is_empty(&session)).then_some(session);
        store
            .update_session(user, &verifier_text(&verifier), session)
            .map_err(port_error)?;
        return Ok(Value::Null);
    }
    let key = key_of(&verifier);
    let mut items = sessions_of(&this)?;
    if is_empty(&session) {
        items.retain(|(k, _)| *k != key);
    } else if let Some(slot) = items.iter_mut().find(|(k, _)| *k == key) {
        slot.1 = session;
    } else {
        items.push((key, session));
    }
    call_in(
        &this,
        "update_sessions",
        vec![back(&PhpValue::Array(items))?],
    )?;
    Ok(Value::Null)
}

/// `update_sessions( $sessions )`: `update_user_meta()` when there are any, else `delete_user_meta()`. Into a store
/// bound at `SESSION_MANAGER`, the whole set: every session removed, then each truthy one stored.
fn meta_sessions_update_sessions(args: &[Value]) -> R {
    let this = a(args, 0);
    let id = sessions::user_id(&user_of(&this)?);
    let sessions_value = a(args, 1);
    if let Some(store) = diverted(Some(&this))? {
        store.destroy_all_sessions(id).map_err(port_error)?;
        if let PhpValue::Array(items) = rust(&sessions_value)? {
            for (key, session) in items {
                if is_empty(&session) {
                    continue;
                }
                let verifier = match key {
                    PhpKey::Int(i) => i.to_string(),
                    PhpKey::Str(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
                };
                store
                    .update_session(id, &verifier, Some(session))
                    .map_err(port_error)?;
            }
        }
        return Ok(Value::Null);
    }
    let user = Value::Int(id.0);
    if is_empty(&rust(&sessions_value)?) {
        call_php("delete_user_meta", &[user, word(sessions::SESSION_TOKENS)])?;
    } else {
        call_php(
            "update_user_meta",
            &[user, word(sessions::SESSION_TOKENS), sessions_value],
        )?;
    }
    Ok(Value::Null)
}

/// `destroy_other_sessions( $verifier )`: `update_sessions( array( $verifier => $this->get_session( $verifier ) ) )`.
fn meta_sessions_destroy_other_sessions(args: &[Value]) -> R {
    let this = a(args, 0);
    let verifier = rust(&a(args, 1))?;
    if let Some(store) = diverted(Some(&this))? {
        let user = sessions::user_id(&user_of(&this)?);
        store
            .destroy_other_sessions(user, &verifier_text(&verifier))
            .map_err(port_error)?;
        return Ok(Value::Null);
    }
    let session = rust(&call_in(&this, "get_session", vec![a(args, 1)])?)?;
    let kept = PhpValue::Array(vec![(key_of(&verifier), session)]);
    call_in(&this, "update_sessions", vec![back(&kept)?])?;
    Ok(Value::Null)
}

/// `destroy_all_sessions()`: `update_sessions( array() )`.
fn meta_sessions_destroy_all_sessions(args: &[Value]) -> R {
    let this = a(args, 0);
    if let Some(store) = diverted(Some(&this))? {
        let user = sessions::user_id(&user_of(&this)?);
        store.destroy_all_sessions(user).map_err(port_error)?;
        return Ok(Value::Null);
    }
    call_in(&this, "update_sessions", vec![Value::Array(Vec::new())])?;
    Ok(Value::Null)
}

/// `drop_sessions()`: `delete_metadata( 'user', 0, 'session_tokens', false, true )`, or the store bound at
/// `SESSION_MANAGER`'s `drop_sessions()`. Static, so no `$this` says whether a subclass inherited it: while another
/// store is bound, every class that keeps this method drops that store's sessions.
fn meta_sessions_drop_sessions(_args: &[Value]) -> R {
    if let Some(store) = diverted(None)? {
        store.drop_sessions().map_err(port_error)?;
        return Ok(Value::Null);
    }
    call_php(
        "delete_metadata",
        &[
            word("user"),
            Value::Int(0),
            word(sessions::SESSION_TOKENS),
            Value::Bool(false),
            Value::Bool(true),
        ],
    )?;
    Ok(Value::Null)
}

/// The native functions, by their names under [`crate::NATIVE`].
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("session_hash_token", session_hash_token),
    ("session_get", session_get),
    ("session_verify", session_verify),
    ("session_create", session_create),
    ("session_update", session_update),
    ("session_destroy", session_destroy),
    ("session_destroy_others", session_destroy_others),
    ("session_is_still_valid", session_is_still_valid),
    ("session_destroy_all", session_destroy_all),
    (
        "session_destroy_all_for_all_users",
        session_destroy_all_for_all_users,
    ),
    ("session_get_all", session_get_all),
    ("meta_sessions_get_sessions", meta_sessions_get_sessions),
    (
        "meta_sessions_prepare_session",
        meta_sessions_prepare_session,
    ),
    ("meta_sessions_get_session", meta_sessions_get_session),
    ("meta_sessions_update_session", meta_sessions_update_session),
    (
        "meta_sessions_update_sessions",
        meta_sessions_update_sessions,
    ),
    (
        "meta_sessions_destroy_other_sessions",
        meta_sessions_destroy_other_sessions,
    ),
    (
        "meta_sessions_destroy_all_sessions",
        meta_sessions_destroy_all_sessions,
    ),
    ("meta_sessions_drop_sessions", meta_sessions_drop_sessions),
];
