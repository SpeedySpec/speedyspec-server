//! pluggable.php's keys, nonces and referer checks (WordPress 7.2-RC2) as natives and pluggable ports: the defaults
//! bound at the seven pluggables' keys ([`NativeSaltSource`], [`NativeKeyedHasher`], [`NativeNonceTick`],
//! [`NativeNonceCreator`], [`NativeNonceVerifier`], [`NativeAdminRefererCheck`] and [`NativeAjaxRefererCheck`]), the
//! Rust surfaces [`NativeKeys`] and [`NativeNonces`] (the admin shell's), and the functions `keys.php` calls
//! (`SpeedySpec\WpUsers\Native\…`).
//!
//! Each default runs the Rust rule (`speedyspec-wp-users`'s keys) over [`KeyPorts`] built from the area's ports, every
//! one resolved from the container on every call. Where RC2 calls a pluggable function, the rule calls its port, so a
//! PHP object bound at the key is honoured by the others. The request's `wp_salt()` cache is the area's
//! [`SaltCache`], replaced when a request starts.
//!
//! No key, salt, token or HMAC is logged or put in an error: the rules answer them as values only, and the area's log
//! line ([`speedyspec_wp_users::KEYS_UNAVAILABLE`]) carries the Secrets API error's `Display`.

use std::ffi::{CString, c_int};
use std::rc::Rc;

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::{KeyPorts, PropertyReader, SaltCache};
use speedyspec_wp_users_contracts::{
    AdminRefererCheck, AjaxRefererCheck, KeyedHasher, Keys, NonceCreator, NonceTick, NonceVerifier,
    Nonces, Redacted, SaltSource, UserError,
};

use crate::Shared;
use crate::adapters::{call_helper, call_php, rust_entry, rust_value};
use crate::native::{Native, R, a, back, port_error, rust};
use crate::query_native::QueryHooks;
use crate::user_native::unavailable;
use crate::write_adapters::live;

/// The schemes with a key and a salt of their own, which [`NativeKeys::available`] reads.
const SCHEMES: [&str; 4] = ["auth", "secure_auth", "logged_in", "nonce"];

fn shared() -> Result<Rc<Shared>, UserError> {
    crate::shared().map_err(|_| unavailable())
}

impl Shared {
    /// This request's `wp_salt()` cache.
    pub(crate) fn salt_cache(&self) -> Rc<SaltCache> {
        self.salts.borrow().clone()
    }
}

/// `$object->$name`, read by PHP (through `__get()`, with PHP's warnings for a value that isn't an object): the
/// `(int) $user->ID` of the user `wp_get_current_user()` answers.
pub(crate) struct PhpProperties;

impl PropertyReader for PhpProperties {
    fn prop(&self, object: &HookValue, name: &str) -> Result<PhpValue, UserError> {
        rust_value(&call_helper(
            "prop",
            &[live(object)?, Value::Str(name.into())],
        )?)
    }
}

/// A pluggable's answer as the rules read it: plain values, a PHP object kept as itself (a live marker), so a rule
/// can pass it on, and PHP gets the very object back.
fn plain(answer: HookValue) -> Result<HookValue, UserError> {
    Ok(to_hook_value(&rust_value(&answer)?))
}

/// The pluggables as the rules call them (Adapter): each argument made the PHP value again, each answer plain.
struct Plain<'a>(&'a Shared);

impl SaltSource for Plain<'_> {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        plain(self.0.salt_source.wp_salt(&live(scheme)?)?)
    }
}

impl KeyedHasher for Plain<'_> {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        plain(
            self.0
                .hasher
                .wp_hash(&live(data)?, &live(scheme)?, &live(algo)?)?,
        )
    }
}

impl NonceTick for Plain<'_> {
    fn wp_nonce_tick(&self, action: &HookValue) -> Result<HookValue, UserError> {
        plain(self.0.tick.wp_nonce_tick(&live(action)?)?)
    }
}

impl NonceVerifier for Plain<'_> {
    fn wp_verify_nonce(
        &self,
        nonce: &HookValue,
        action: &HookValue,
    ) -> Result<HookValue, UserError> {
        plain(
            self.0
                .verifier
                .wp_verify_nonce(&live(nonce)?, &live(action)?)?,
        )
    }
}

/// Runs `body` over the keys' ports, as a Rust caller's or a native's use of the area.
fn keyed<T>(body: impl FnOnce(&Shared, &KeyPorts) -> Result<T, UserError>) -> Result<T, UserError> {
    rust_entry(|| {
        let shared = shared()?;
        let hooks = QueryHooks(&shared.hooks);
        let pluggables = Plain(&shared);
        let log = shared.log.borrow().clone();
        let log = move |event: &str, detail: &str| log(event, detail);
        let ports = KeyPorts {
            hooks: &hooks,
            constants: shared.constants.as_ref(),
            translator: shared.translator.as_ref(),
            notices: shared.notices.as_ref(),
            sites: shared.sites.as_ref(),
            network: &shared.network,
            secrets: shared.secrets.as_ref(),
            salt: &pluggables,
            hasher: &pluggables,
            tick: &pluggables,
            verifier: &pluggables,
            current: shared.getter.as_ref(),
            token: shared.token.as_ref(),
            hmac: shared.hmac.as_ref(),
            redirects: shared.redirects.as_ref(),
            stops: shared.stops.as_ref(),
            request: shared.request.as_ref(),
            clock: shared.clock.as_ref(),
            props: &PhpProperties,
            log: &log,
        };
        body(&shared, &ports)
    })
}

/// `wp_salt()`'s default (pluggable.php L2594-L2707), bound at `SALT_SOURCE`.
pub struct NativeSaltSource;

impl SaltSource for NativeSaltSource {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        keyed(|shared, ports| {
            let scheme = rust_value(scheme)?;
            let (value, _) = speedyspec_wp_users::salt(&scheme, &shared.salt_cache(), ports)?;
            crate::adapters::php_value(&value)
        })
    }
}

/// `wp_hash()`'s default (pluggable.php L2730-L2746), bound at `KEYED_HASHER`: `wp_salt()` through its port.
pub struct NativeKeyedHasher;

impl KeyedHasher for NativeKeyedHasher {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        keyed(|_, ports| {
            let (data, scheme, algo) = (rust_value(data)?, rust_value(scheme)?, rust_value(algo)?);
            let hashed = speedyspec_wp_users::hash(&data, &scheme, &algo, ports)?;
            crate::adapters::php_value(&hashed)
        })
    }
}

/// `wp_nonce_tick()`'s default (pluggable.php L2451-L2464), bound at `NONCE_TICK`.
pub struct NativeNonceTick;

impl NonceTick for NativeNonceTick {
    fn wp_nonce_tick(&self, action: &HookValue) -> Result<HookValue, UserError> {
        keyed(|_, ports| {
            let tick = speedyspec_wp_users::nonce_tick(&rust_value(action)?, ports)?;
            crate::adapters::php_value(&tick)
        })
    }
}

/// `wp_create_nonce()`'s default (pluggable.php L2546-L2558), bound at `NONCE_CREATOR`.
pub struct NativeNonceCreator;

impl NonceCreator for NativeNonceCreator {
    fn wp_create_nonce(&self, action: &HookValue) -> Result<HookValue, UserError> {
        keyed(|_, ports| {
            let nonce = speedyspec_wp_users::create_nonce(&rust_value(action)?, ports)?;
            crate::adapters::php_value(&nonce)
        })
    }
}

/// `wp_verify_nonce()`'s default (pluggable.php L2481-L2530), bound at `NONCE_VERIFIER`. It hands the rule this
/// request's [`SaltCache`], whose `nonce` entry says whether the key is a stand-in: then nothing verifies.
pub struct NativeNonceVerifier;

impl NonceVerifier for NativeNonceVerifier {
    fn wp_verify_nonce(
        &self,
        nonce: &HookValue,
        action: &HookValue,
    ) -> Result<HookValue, UserError> {
        keyed(|shared, ports| {
            let (nonce, action) = (rust_value(nonce)?, rust_value(action)?);
            let answer =
                speedyspec_wp_users::verify_nonce(&nonce, &action, &shared.salt_cache(), ports)?;
            crate::adapters::php_value(&answer)
        })
    }
}

/// `check_admin_referer()`'s default (pluggable.php L1380-L1406), bound at `ADMIN_REFERER_CHECK`.
pub struct NativeAdminRefererCheck;

impl AdminRefererCheck for NativeAdminRefererCheck {
    fn check_admin_referer(
        &self,
        action: &HookValue,
        query_arg: &HookValue,
    ) -> Result<HookValue, UserError> {
        keyed(|_, ports| {
            let (action, query_arg) = (rust_value(action)?, rust_value(query_arg)?);
            let answer = speedyspec_wp_users::check_admin_referer(&action, &query_arg, ports)?;
            crate::adapters::php_value(&answer)
        })
    }
}

/// `check_ajax_referer()`'s default (pluggable.php L1427-L1464), bound at `AJAX_REFERER_CHECK`.
pub struct NativeAjaxRefererCheck;

impl AjaxRefererCheck for NativeAjaxRefererCheck {
    fn check_ajax_referer(
        &self,
        action: &HookValue,
        query_arg: &HookValue,
        stop: &HookValue,
    ) -> Result<HookValue, UserError> {
        keyed(|_, ports| {
            let (action, query_arg, stop) = (
                rust_value(action)?,
                rust_value(query_arg)?,
                rust_value(stop)?,
            );
            let answer =
                speedyspec_wp_users::check_ajax_referer(&action, &query_arg, &stop, ports)?;
            crate::adapters::php_value(&answer)
        })
    }
}

/// The keys from Rust, bound at `KEYS`, through the same door as `wp_salt()` and `wp_hash()`: both read the port at
/// `SALT_SOURCE`, so a PHP-bound `SaltSource` is honoured by [`Keys::salt`] and [`Keys::hash`] alike. Both fail
/// closed: a stand-in key (the Secrets API could not answer) is never answered, and neither is an empty one (a `salt`
/// filter or a PHP-bound `SaltSource` answering `''`, `'0'`, `null` or `false`), which would sign with an empty HMAC
/// key. The PHP door is RC2's: `wp_salt()` answers whatever the filter gave.
///
/// The stand-in flag lives in the request's [`SaltCache`], which only the native `SaltSource` fills. A PHP-bound
/// `SaltSource` leaves no entry there, so its answer is trusted as the key it gives. `hash` computes before it checks
/// the flag (the rule fills the cache); a stand-in's HMAC is dropped, never answered.
///
/// [`Keys::available`] computes the four schemes' keys the request hasn't yet (without the `salt` filter, so the
/// request's hook trace is RC2's), then reads their flags: it answers whether the Secrets API can answer the keys,
/// even first thing in a request. With a PHP-bound `SaltSource` it is `true`: that source is trusted, as above.
pub struct NativeKeys;

/// The error of a key that is only a stand-in.
fn stand_in(scheme: &str) -> UserError {
    UserError::Secrets(format!(
        "the {scheme} key is a per-request stand-in: the Secrets API could not answer"
    ))
}

/// The error of a key that PHP finds empty (`''` or `'0'`, as `null`, `false` and `0` become).
fn empty_key(scheme: &str) -> UserError {
    UserError::Secrets(format!(
        "the {scheme} key is empty: the salt filter or the bound SaltSource answered a falsy value"
    ))
}

/// Whether `key`, as `hash_hmac()` is given it, is one PHP finds falsy.
fn is_empty_key(key: &[u8]) -> bool {
    matches!(key, [] | [b'0'])
}

/// `wp_salt()` as [`Keys::hash`] reaches it through the rule: the port's answer, refused when it is a scalar PHP
/// finds empty. An array or object goes on to the rule, which refuses it with `hash_hmac()`'s `TypeError`.
struct NonEmpty<'a> {
    salt: &'a dyn SaltSource,
    scheme: &'a str,
}

impl SaltSource for NonEmpty<'_> {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        let answer = self.salt.wp_salt(scheme)?;
        let value = rust_value(&answer)?;
        if matches!(
            value,
            PhpValue::Null
                | PhpValue::Bool(_)
                | PhpValue::Int(_)
                | PhpValue::Float(_)
                | PhpValue::Str(_)
        ) && is_empty_key(&to_php_string(&value))
        {
            return Err(empty_key(self.scheme));
        }
        Ok(answer)
    }
}

/// The key `hash_hmac()` would be given, as `wp_hash()` hands it over: a string as itself, a scalar as PHP converts
/// it (`true` is `1`, `null` and `false` are `''`, a number its digits), an array or an object refused with
/// `hash_hmac()`'s `TypeError`, as [`speedyspec_wp_users::hash`] refuses them.
fn hmac_key(answer: PhpValue) -> Result<Vec<u8>, UserError> {
    let given = |kind: &str| {
        UserError::Type(format!(
            "hash_hmac(): Argument #3 ($key) must be of type string, {kind} given"
        ))
    };
    match answer {
        PhpValue::Str(bytes) => Ok(bytes),
        PhpValue::Array(_) => Err(given("array")),
        PhpValue::Null | PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) => {
            Ok(to_php_string(&answer))
        }
        _ => Err(given("object")),
    }
}

impl Keys for NativeKeys {
    fn salt(&self, scheme: &str) -> Result<Redacted, UserError> {
        keyed(|shared, ports| {
            let answer = ports.salt.wp_salt(&HookValue::Str(scheme.into()))?;
            if shared.salt_cache().stand_in(scheme.as_bytes()) == Some(true) {
                return Err(stand_in(scheme));
            }
            let key = hmac_key(rust_value(&answer)?)?;
            if is_empty_key(&key) {
                return Err(empty_key(scheme));
            }
            Ok(Redacted::new(key))
        })
    }

    fn hash(&self, data: &[u8], scheme: &str, algo: &str) -> Result<String, UserError> {
        keyed(|shared, ports| {
            let salt = NonEmpty {
                salt: ports.salt,
                scheme,
            };
            let ports = KeyPorts {
                salt: &salt,
                ..*ports
            };
            let hashed = speedyspec_wp_users::hash(
                &PhpValue::Str(data.to_vec()),
                &PhpValue::Str(scheme.as_bytes().to_vec()),
                &PhpValue::Str(algo.as_bytes().to_vec()),
                &ports,
            )?;
            if shared.salt_cache().stand_in(scheme.as_bytes()) == Some(true) {
                return Err(stand_in(scheme));
            }
            match hashed {
                PhpValue::Str(hex) => Ok(String::from_utf8_lossy(&hex).into_owned()),
                _ => Err(UserError::Hook(
                    "wp_hash() answered a value that isn't a string".into(),
                )),
            }
        })
    }

    /// Computes any scheme not yet in this request's cache, without the `salt` filter, then answers whether
    /// every key is real. As the request's first key computation it takes the `$duplicated_keys` snapshot
    /// (with its `gettext` calls) that a later `wp_salt()` would otherwise take, and on a fresh store it
    /// creates all eight keys, firing `speedyspec_secret_changed` once for each.
    fn available(&self) -> Result<bool, UserError> {
        keyed(|shared, ports| {
            if !shared.salt_source.is_fallback() {
                return Ok(true);
            }
            let cache = shared.salt_cache();
            for scheme in SCHEMES {
                speedyspec_wp_users::ensure(&PhpValue::Str(scheme.into()), &cache, ports)?;
            }
            Ok(SCHEMES
                .iter()
                .all(|scheme| cache.stand_in(scheme.as_bytes()) != Some(true)))
        })
    }
}

/// The admin shell's nonces, bound at `NONCES`: `wp_create_nonce()` and `wp_verify_nonce()` through their ports, for
/// the current user and session. A key failure makes a nonce that never verifies. A nonce that can't be made (a hook
/// threw, a port failed) is `""`, and [`crate::NONCE_FAILED`] goes to the area's log with the error's `Display`.
pub struct NativeNonces;

impl Nonces for NativeNonces {
    fn create(&self, action: &str) -> String {
        let made = rust_entry(|| {
            rust_value(
                &shared()?
                    .creator
                    .wp_create_nonce(&HookValue::Str(action.into()))?,
            )
        });
        let failure = match made {
            Ok(PhpValue::Str(nonce)) => return String::from_utf8_lossy(&nonce).into_owned(),
            Ok(_) => "wp_create_nonce() answered a value that isn't a string".to_owned(),
            Err(error) => error.to_string(),
        };
        // The contract answers a string: an empty nonce, which never verifies. The cause goes to the area's log.
        if let Ok(shared) = shared() {
            let log = shared.log.borrow().clone();
            log(crate::NONCE_FAILED, &failure);
        }
        String::new()
    }

    fn verify(&self, nonce: &str, action: &str) -> Option<u8> {
        let answer = rust_entry(|| {
            rust_value(&shared()?.verifier.wp_verify_nonce(
                &HookValue::Str(nonce.into()),
                &HookValue::Str(action.into()),
            )?)
        });
        match answer {
            Ok(PhpValue::Int(1)) => Some(1),
            Ok(PhpValue::Int(2)) => Some(2),
            _ => None,
        }
    }
}

// ----- The natives keys.php calls.

/// A port's failure as PHP sees it. While PHP's `die` unwinds, the engine throws nothing over it, so a stop ends the
/// native quietly; any later error (a shutdown function's, a destructor's) is thrown as RC2 throws it.
fn key_error(error: UserError) -> NativeError {
    port_error(error)
}

/// A port's answer as PHP holds it.
fn out(answer: Result<HookValue, UserError>) -> R {
    let answer = answer.map_err(key_error)?;
    back(&rust(&answer)?)
}

fn area() -> Result<Rc<Shared>, NativeError> {
    crate::shared()
}

/// `wp_salt( $scheme )`, through the port at `SALT_SOURCE`.
fn wp_salt(args: &[Value]) -> R {
    out(area()?.salt_source.wp_salt(&a(args, 0)))
}

/// `wp_hash( $data, $scheme, $algo )`, through the port at `KEYED_HASHER`.
fn wp_hash(args: &[Value]) -> R {
    out(area()?
        .hasher
        .wp_hash(&a(args, 0), &a(args, 1), &a(args, 2)))
}

/// `wp_nonce_tick( $action )`, through the port at `NONCE_TICK`.
fn wp_nonce_tick(args: &[Value]) -> R {
    out(area()?.tick.wp_nonce_tick(&a(args, 0)))
}

/// `wp_create_nonce( $action )`, through the port at `NONCE_CREATOR`.
fn wp_create_nonce(args: &[Value]) -> R {
    out(area()?.creator.wp_create_nonce(&a(args, 0)))
}

/// `wp_verify_nonce( $nonce, $action )`, through the port at `NONCE_VERIFIER`.
fn wp_verify_nonce(args: &[Value]) -> R {
    out(area()?.verifier.wp_verify_nonce(&a(args, 0), &a(args, 1)))
}

/// `check_admin_referer( $action, $query_arg )`, through the port at `ADMIN_REFERER_CHECK`.
fn check_admin_referer(args: &[Value]) -> R {
    out(area()?
        .admin_referer
        .check_admin_referer(&a(args, 0), &a(args, 1)))
}

/// `check_ajax_referer( $action, $query_arg, $stop )`, through the port at `AJAX_REFERER_CHECK`.
fn check_ajax_referer(args: &[Value]) -> R {
    out(area()?
        .ajax_referer
        .check_ajax_referer(&a(args, 0), &a(args, 1), &a(args, 2)))
}

thread_local! {
    /// Whether the area itself is calling [`engine_error`] right now ([`raise_engine_error`]).
    static ENGINE_ERROR_ARMED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Raises a PHP engine error through [`engine_error`], the one caller it serves: the native is armed for this call
/// only, so PHP code calling it is refused. Through PHP (not `zend_error` from Rust), so a user error handler that
/// throws is caught and reported as any PHP failure is.
pub(crate) fn raise_engine_error(level: i64, message: String) -> Result<(), UserError> {
    ENGINE_ERROR_ARMED.with(|armed| armed.set(true));
    let raised = call_php(
        &format!("{}engine_error", crate::NATIVE),
        &[Value::Int(level), Value::Str(message)],
    );
    ENGINE_ERROR_ARMED.with(|armed| armed.set(false));
    raised.map(|_| ())
}

/// Raises a PHP engine error (`E_WARNING`, `E_NOTICE` or `E_DEPRECATED`) as the engine raises its own, with no
/// function prefix: "A non-numeric value encountered", "Array to string conversion", the null-argument deprecations.
/// PHP's `trigger_error()` takes only the `E_USER_*` levels.
///
/// Not callable from PHP: only [`raise_engine_error`] arms it, and the arming is spent on entry, so an error handler
/// it reaches can't call it either. Any other call throws `Error`.
fn engine_error(args: &[Value]) -> R {
    if !ENGINE_ERROR_ARMED.with(|armed| armed.replace(false)) {
        return Err(NativeError::throw(
            "Error",
            format!(
                "{}engine_error() is private to the users area",
                crate::NATIVE
            ),
        ));
    }
    let level = match a(args, 0) {
        Value::Int(level @ (2 | 8 | 8192)) => level,
        _ => 2,
    };
    let mut message = to_php_string(&rust(&a(args, 1))?);
    message.retain(|b| *b != 0);
    let message = CString::new(message).unwrap_or_default();
    // SAFETY: inside a native function of a running request; the message goes as `%s`'s argument, never as the
    // format, and both strings outlive the call.
    unsafe {
        speedyspec_php::ext_php_rs::ffi::zend_error(
            level as c_int,
            c"%s".as_ptr(),
            message.as_ptr(),
        );
    }
    Ok(Value::Null)
}

/// The native functions, by their names under [`crate::NATIVE`].
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("wp_salt", wp_salt),
    ("wp_hash", wp_hash),
    ("wp_nonce_tick", wp_nonce_tick),
    ("wp_create_nonce", wp_create_nonce),
    ("wp_verify_nonce", wp_verify_nonce),
    ("check_admin_referer", check_admin_referer),
    ("check_ajax_referer", check_ajax_referer),
    ("engine_error", engine_error),
];
