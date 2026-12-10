//! `WP_Session_Tokens` (class-wp-session-tokens.php L15-L290) and `WP_User_Meta_Session_Tokens`
//! (class-wp-user-meta-session-tokens.php L17-L130), WordPress 7.2-RC2, as steps over [`AuthPorts`].
//!
//! - [`new_session`] is `create()` up to its `update()`: the `attach_session_information` keys, then `expiration`,
//!   `ip`, `ua` (unslashed) and `login`, and a 43-character token from `wp_generate_password( 43, false, false )`.
//!   The caller stores the session under [`verifier`]`( token )`, as `create()` calls `$this->update()`, so a
//!   manager subclass's storage runs.
//! - [`read`] is `WP_User_Meta_Session_Tokens::get_sessions()`: a bare `int` becomes `array( 'expiration' => $int )`
//!   ([`prepare`]) and expired sessions are dropped ([`is_still_valid`]), in the stored order. The purge is never
//!   written back on its own, as in RC2.
//! - [`Sessions`] holds one user's set for `get_session()`, `update_session()`, `destroy_other_sessions()` and
//!   `destroy_all_sessions()`, and [`write()`] is `update_sessions()`: `update_user_meta()` for a non-empty set,
//!   `delete_user_meta()` for an empty one.
//!
//! A [`Session`] is RC2's PHP array with its key order, so the stored row serializes byte for byte as WordPress's.
//! The raw token only ever leaves [`new_session`] as a [`Redacted`]; the rules hash it and never log it.
//!
//! Patterns: Data Mapper ([`read`] and [`write()`] between the `session_tokens` row and a [`Sessions`]), Composed
//! Method ([`new_session`]'s steps) and Observer (`attach_session_information` through the Hook API).

use std::fmt;

use sha2::{Digest, Sha256};
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookName, HookValue};
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_users_contracts::{Redacted, UserError};

use super::AuthPorts;
use crate::php::{hook_error, hv, numeric_string, pv, skey};
use crate::values::{key_of, set};
use crate::wp_unslash;

/// The user meta key `WP_User_Meta_Session_Tokens` stores the sessions under.
///
/// This is the only manager bound: [`read`]'s `storage` is the key of the `session_token_manager` filter's
/// default answer. Another manager class (a `WP_Session_Tokens` subclass a plugin names) keeps its own storage in
/// PHP and is reached there, not through these rules.
pub const SESSION_TOKENS: &str = "session_tokens";

/// One session: the PHP value stored under its verifier, normally an array of `expiration`, `ip`, `ua`, `login` and
/// whatever `attach_session_information` added, in that stored order.
///
/// It holds no token, only what WordPress stores, so its `Debug` is the value's.
#[derive(Clone, Debug, PartialEq)]
pub struct Session(PhpValue);

impl Session {
    /// The stored value.
    pub fn value(&self) -> &PhpValue {
        &self.0
    }

    /// The stored value, taken.
    pub fn into_value(self) -> PhpValue {
        self.0
    }

    /// `$session['expiration']` as PHP reads it from an array; `null` when the session isn't an array or lacks the
    /// key.
    fn expiration(&self) -> &PhpValue {
        match &self.0 {
            PhpValue::Array(items) => items
                .iter()
                .find(|(k, _)| *k == skey(b"expiration"))
                .map_or(&PhpValue::Null, |(_, v)| v),
            _ => &PhpValue::Null,
        }
    }
}

/// One user's sessions by verifier, in the stored order, and the meta key they were read from.
///
/// `Debug` shows the key and the count only.
#[derive(Clone, PartialEq)]
pub struct Sessions {
    storage: String,
    entries: Vec<(PhpKey, Session)>,
}

impl Sessions {
    /// No sessions, to be written under `storage`: `destroy_all_sessions()`'s `update_sessions( array() )`.
    pub fn empty(storage: &str) -> Sessions {
        Sessions {
            storage: storage.to_owned(),
            entries: Vec::new(),
        }
    }

    /// The user meta key these sessions are stored under.
    pub fn storage(&self) -> &str {
        &self.storage
    }

    /// `get_session( $verifier )`: `$sessions[ $verifier ] ?? null`.
    pub fn get(&self, verifier: &str) -> Option<&Session> {
        let key = verifier_key(verifier);
        self.entries
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, session)| session)
            .filter(|session| !matches!(session.0, PhpValue::Null))
    }

    /// `update_session( $verifier, $session )`'s change to the set: a truthy session is set under the verifier (in
    /// place when it is there, else appended), anything else unsets it. [`write()`] then stores the set.
    pub fn update(&mut self, verifier: &str, session: Option<Session>) {
        let key = verifier_key(verifier);
        match session {
            Some(session) if !is_empty(&session.0) => {
                match self.entries.iter_mut().find(|(k, _)| *k == key) {
                    Some(slot) => slot.1 = session,
                    None => self.entries.push((key, session)),
                }
            }
            _ => self.entries.retain(|(k, _)| *k != key),
        }
    }

    /// `destroy_other_sessions( $verifier )`'s set: `array( $verifier => $session )`, where the session is
    /// `get_session( $verifier )` (`null` when there is none, which RC2 stores as it is).
    pub fn keep_only(&mut self, verifier: &str) {
        let session = self
            .get(verifier)
            .cloned()
            .unwrap_or(Session(PhpValue::Null));
        self.entries = vec![(verifier_key(verifier), session)];
    }

    /// `get_all()`: `array_values( $this->get_sessions() )`.
    pub fn all(&self) -> Vec<Session> {
        self.entries
            .iter()
            .map(|(_, session)| session.clone())
            .collect()
    }

    /// How many sessions the set holds.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the set is empty, which [`write()`] stores by deleting the row.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The set as the PHP array WordPress stores.
    pub fn to_value(&self) -> PhpValue {
        PhpValue::Array(
            self.entries
                .iter()
                .map(|(k, session)| (k.clone(), session.0.clone()))
                .collect(),
        )
    }
}

impl fmt::Debug for Sessions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sessions")
            .field("storage", &self.storage)
            .field("count", &self.entries.len())
            .finish_non_exhaustive()
    }
}

/// `$sessions[ $verifier ]`'s key: PHP stores a canonical decimal integer string under an int key.
fn verifier_key(verifier: &str) -> PhpKey {
    key_of(&PhpValue::Str(verifier.as_bytes().to_vec()))
}

/// `prepare_session( $session )`: a bare `int` (WordPress before 4.0 stored only the expiration) becomes
/// `array( 'expiration' => $session )`; any other value is kept as it is.
pub fn prepare(value: PhpValue) -> Session {
    match value {
        PhpValue::Int(expiration) => Session(PhpValue::Array(vec![(
            skey(b"expiration"),
            PhpValue::Int(expiration),
        )])),
        other => Session(other),
    }
}

/// `is_still_valid( $session )`: `$session['expiration'] >= time()` by PHP 8's comparison rules, with `now` as
/// `time()`.
///
/// A session that isn't an array reads its expiration as `null`, so it isn't valid. (A string session is PHP's
/// `TypeError` in RC2; [`read`] raises it before asking.)
pub fn is_still_valid(session: &Session, now: i64) -> bool {
    at_least(session.expiration(), now)
}

/// `$value >= $now` for an `int` `$now`, as PHP 8 compares.
pub(crate) fn at_least(value: &PhpValue, now: i64) -> bool {
    match value {
        // null and bool compare as bools.
        PhpValue::Null => now == 0,
        PhpValue::Bool(b) => *b || now == 0,
        PhpValue::Int(i) => *i >= now,
        PhpValue::Float(f) => *f >= now as f64,
        PhpValue::Str(s) if numeric_string(s) => {
            let text = String::from_utf8_lossy(s);
            let text = text
                .trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
            match text.parse::<i64>() {
                Ok(i) => i >= now,
                Err(_) => text.parse::<f64>().is_ok_and(|f| f >= now as f64),
            }
        }
        // A non-numeric string is compared with the int's decimal string, byte by byte.
        PhpValue::Str(s) => s.as_slice() >= now.to_string().as_bytes(),
        // An array or an object is always greater.
        _ => true,
    }
}

/// `$this->hash_token( $token )`: `hash( 'sha256', $token )`, lowercase hex.
pub fn verifier(token: &Redacted) -> String {
    Sha256::digest(token.expose())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `create( $expiration )` up to its `update()`: the session RC2 builds and the token it generates, for
/// `$this->user_id` `user`.
///
/// The steps, in RC2's order:
/// 1. `apply_filters( 'attach_session_information', array(), $this->user_id )`;
/// 2. `$session['expiration'] = $expiration` (an answer PHP can't index is PHP's `TypeError` or `Error`; `null` and
///    `false` become arrays);
/// 3. `ip` from `$_SERVER['REMOTE_ADDR']` and `ua` from `wp_unslash( $_SERVER['HTTP_USER_AGENT'] )`, each only when
///    not `empty()`;
/// 4. `login` as `time()`;
/// 5. the token, `wp_generate_password( 43, false, false )`, which fires `random_password`.
///
/// The caller stores the session under [`verifier`]`( &token )` (`$this->update( $token, $session )`).
pub fn new_session(
    ports: &AuthPorts,
    user: &PhpValue,
    expiration: &PhpValue,
) -> Result<(Redacted, Session), UserError> {
    let attached = ports
        .hooks
        .apply_filters(
            &HookName::from("attach_session_information"),
            HookValue::Array(Vec::new()),
            vec![hv(user)],
        )
        .map_err(hook_error)?;
    let mut session = writable(pv(&attached))?;
    set(&mut session, skey(b"expiration"), expiration.clone());
    if let Some(ip) = ports.request.server("REMOTE_ADDR")?
        && !is_empty(&ip)
    {
        set(&mut session, skey(b"ip"), ip);
    }
    if let Some(ua) = ports.request.server("HTTP_USER_AGENT")?
        && !is_empty(&ua)
    {
        set(&mut session, skey(b"ua"), wp_unslash(&ua));
    }
    set(&mut session, skey(b"login"), PhpValue::Int(now(ports)?));
    // The token's bytes move into the Redacted without a copy, so no plain copy is left behind to be freed.
    let token = match ports.passwords.generate(43, false)? {
        PhpValue::Str(bytes) => Redacted::new(bytes),
        other => Redacted::new(to_php_string(&other)),
    };
    Ok((token, Session(session)))
}

/// The filter's answer made ready for `$session['expiration'] = …`, or the throwable PHP raises for it.
fn writable(answer: Option<PhpValue>) -> Result<PhpValue, UserError> {
    match answer {
        Some(PhpValue::Null | PhpValue::Bool(false)) => Ok(PhpValue::Array(Vec::new())),
        Some(array @ PhpValue::Array(_)) => Ok(array),
        Some(PhpValue::Str(_)) => Err(string_offset()),
        Some(PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Bool(true)) => {
            Err(UserError::Thrown {
                class: "Error".into(),
                message: "Cannot use a scalar value as an array".into(),
            })
        }
        Some(other) => Err(object_offset(object_class(&other))),
        None => Err(object_offset("object")),
    }
}

/// The class of a value PHP holds as an object (an enum case included).
fn object_class(value: &PhpValue) -> &str {
    match value {
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class,
        _ => "object",
    }
}

/// PHP's `TypeError` for indexing a string with `'expiration'`.
fn string_offset() -> UserError {
    UserError::Type("Cannot access offset of type string on string".into())
}

/// PHP's `Error` for indexing an object that isn't `ArrayAccess`.
fn object_offset(class: &str) -> UserError {
    UserError::Thrown {
        class: "Error".into(),
        message: format!("Cannot use object of type {class} as array"),
    }
}

/// `time()`: the seconds of the clock's `microtime()` (`"0.12345600 1700000000"`).
///
/// An answer without readable seconds is an error, never `0`: a clock at 0 would make every expired session
/// valid, so the rules fail closed.
pub(crate) fn now(ports: &AuthPorts) -> Result<i64, UserError> {
    let micro = ports.clock.microtime()?;
    String::from_utf8_lossy(&micro)
        .split(' ')
        .nth(1)
        .and_then(|s| s.trim().parse().ok())
        .ok_or_else(|| UserError::Hook("microtime() answered no readable seconds".into()))
}

/// The `user` meta type.
fn user_meta() -> Result<MetaType, UserError> {
    MetaType::new("user").ok_or_else(|| UserError::Hook("the user meta type".into()))
}

/// `absint( $user_id )`, as `get_metadata()` and the other meta functions take the object id.
fn object(user: &PhpValue) -> ObjectId {
    ObjectId(to_php_int(user).unsigned_abs())
}

/// `get_sessions()`: `get_user_meta( $this->user_id, $storage, true )`; a value that isn't an array is no sessions;
/// each session through [`prepare`], then only those [`is_still_valid`], keys and order kept.
///
/// `storage` is the meta key, [`SESSION_TOKENS`] for `WP_User_Meta_Session_Tokens`. A stored string session is
/// PHP's `TypeError` and a stored object PHP's `Error`, as `is_still_valid()`'s offset read raises them.
pub fn read(ports: &AuthPorts, storage: &str, user: &PhpValue) -> Result<Sessions, UserError> {
    let stored = ports
        .meta
        .get(
            &user_meta()?,
            object(user),
            Some(&MetaKey::new(storage.as_bytes().to_vec())),
            true,
        )
        .map_err(|e| UserError::Hook(e.to_string()))?;
    let mut sessions = Sessions::empty(storage);
    let PhpValue::Array(items) = stored else {
        return Ok(sessions);
    };
    let now = now(ports)?;
    let prepared: Vec<(PhpKey, Session)> =
        items.into_iter().map(|(k, v)| (k, prepare(v))).collect();
    for (key, session) in prepared {
        match &session.0 {
            PhpValue::Str(_) => return Err(string_offset()),
            PhpValue::Null
            | PhpValue::Bool(_)
            | PhpValue::Int(_)
            | PhpValue::Float(_)
            | PhpValue::Array(_) => {}
            other => return Err(object_offset(object_class(other))),
        }
        if is_still_valid(&session, now) {
            sessions.entries.push((key, session));
        }
    }
    Ok(sessions)
}

/// `update_sessions( $sessions )`: `update_user_meta( $this->user_id, $storage, $sessions )` when the set isn't
/// empty, else `delete_user_meta( $this->user_id, $storage )`. Either fires the user meta hooks.
pub fn write(ports: &AuthPorts, user: &PhpValue, sessions: &Sessions) -> Result<(), UserError> {
    let meta_type = user_meta()?;
    let key = MetaKey::new(sessions.storage.as_bytes().to_vec());
    if sessions.is_empty() {
        ports
            .meta
            .delete(&meta_type, object(user), &key, None, false)
            .map_err(|e| UserError::Hook(e.to_string()))?;
    } else {
        ports
            .meta
            .update(&meta_type, object(user), &key, sessions.to_value(), None)
            .map_err(|e| UserError::Hook(e.to_string()))?;
    }
    Ok(())
}

/// `WP_User_Meta_Session_Tokens`, the `session_token_manager` filter's default answer.
pub const USER_META_SESSION_TOKENS: &str = "WP_User_Meta_Session_Tokens";

/// `WP_Session_Tokens::get_instance( $user_id )`, then its `verify()` or `create()`: how the cookie rules reach the
/// session store (Strategy). [`UserMetaSessions`] is WordPress's own class in Rust; the PHP crate binds one that
/// constructs whatever class `session_token_manager` names, so a plugin's storage runs.
pub trait SessionManager {
    /// `WP_Session_Tokens::get_instance( $user )->verify( $token )`: whether the token's session exists and is
    /// still valid.
    fn verify(
        &self,
        ports: &AuthPorts,
        user: &PhpValue,
        token: &PhpValue,
    ) -> Result<bool, UserError>;

    /// `WP_Session_Tokens::get_instance( $user )->create( $expiration )`: stores a new session and answers its
    /// token.
    fn create(
        &self,
        ports: &AuthPorts,
        user: &PhpValue,
        expiration: &PhpValue,
    ) -> Result<Redacted, UserError>;
}

/// `WP_User_Meta_Session_Tokens`: the sessions in the `session_tokens` user meta row, through [`read`] and
/// [`write()`].
///
/// `get_instance()` applies `session_token_manager` first, as RC2 does. When the filter names another class, only
/// PHP can construct it, so this answers an error rather than guess: the caller signs nobody in.
pub struct UserMetaSessions;

impl UserMetaSessions {
    /// `get_instance()`'s `apply_filters( 'session_token_manager', 'WP_User_Meta_Session_Tokens' )`, which must still
    /// name WordPress's class (PHP's class names are case-insensitive).
    fn instance(ports: &AuthPorts) -> Result<(), UserError> {
        let manager = ports
            .hooks
            .apply_filters(
                &HookName::from("session_token_manager"),
                HookValue::Str(USER_META_SESSION_TOKENS.into()),
                Vec::new(),
            )
            .map_err(hook_error)?;
        match pv(&manager) {
            Some(PhpValue::Str(name))
                if name.eq_ignore_ascii_case(USER_META_SESSION_TOKENS.as_bytes()) =>
            {
                Ok(())
            }
            _ => Err(UserError::Hook(
                "session_token_manager names a class only PHP can construct".into(),
            )),
        }
    }
}

impl SessionManager for UserMetaSessions {
    /// `verify( $token )`: `(bool) $this->get_session( $this->hash_token( $token ) )`.
    fn verify(
        &self,
        ports: &AuthPorts,
        user: &PhpValue,
        token: &PhpValue,
    ) -> Result<bool, UserError> {
        Self::instance(ports)?;
        let token = Redacted::new(to_php_string(token));
        let sessions = read(ports, SESSION_TOKENS, user)?;
        Ok(sessions
            .get(&verifier(&token))
            .is_some_and(|session| !is_empty(session.value())))
    }

    /// `create( $expiration )`: [`new_session`], then `update( $token, $session )`, which reads the set, sets the
    /// session under its verifier and writes the set back.
    fn create(
        &self,
        ports: &AuthPorts,
        user: &PhpValue,
        expiration: &PhpValue,
    ) -> Result<Redacted, UserError> {
        Self::instance(ports)?;
        let (token, session) = new_session(ports, user, expiration)?;
        let mut sessions = read(ports, SESSION_TOKENS, user)?;
        sessions.update(&verifier(&token), Some(session));
        write(ports, user, &sessions)?;
        Ok(token)
    }
}
