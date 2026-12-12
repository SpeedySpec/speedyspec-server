//! The keys' and nonces' ports to code the users port doesn't own, as PHP adapters: `wp_get_session_token()`
//! ([`PhpSessionTokenSource`]), PHP's `hash_hmac()` and `hash_hmac_algos()` ([`PhpHashHmac`]), `admin_url()` and
//! `wp_get_referer()` ([`PhpRedirects`]), and the stops ([`PhpDie`]: `wp_nonce_ays()`, `wp_die()`, `wp_doing_ajax()`
//! and PHP's `die`, through the private `SpeedySpec\WpUsers\Php\stop()`); then [`Resolved`] for each keys port.
//!
//! Each adapter calls WordPress's function when it is declared and gives the contracts' neutral answer otherwise. None
//! of them logs what it is given: `hash_hmac()`'s key is a salt.

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_secrets_contracts::{
    Scope, Secret, SecretName, SecretsError, SecretsStore, Zeroizing,
};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::{
    AdminRefererCheck, AjaxRefererCheck, Die, HashHmac, KeyedHasher, Keys, NonceCreator, NonceTick,
    NonceVerifier, Nonces, Redacted, Redirects, SaltSource, SessionTokenSource, Stop, UserError,
};

use crate::adapters::{
    Resolved, call_helper, call_php, exists, failed, not_parked, park_hook, php_value, rust_value,
    truthy,
};
use crate::codec::{Thrown, string};
use crate::write_adapters::live;

fn word(text: &str) -> Value {
    Value::Str(text.into())
}

/// `function( ...$args )` when it is declared, else `neutral`.
fn call_or(function: &str, args: &[Value], neutral: Value) -> Result<Value, UserError> {
    not_parked()?;
    if !exists(function) {
        return Ok(neutral);
    }
    call_php(function, args)
}

/// user.php's `wp_get_session_token()`; `''` when it isn't declared.
pub struct PhpSessionTokenSource;

impl SessionTokenSource for PhpSessionTokenSource {
    fn token(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or("wp_get_session_token", &[], word(""))?)
    }
}

/// PHP's `hash_hmac_algos()` and `hash_hmac()`: the running PHP's list, and its own HMAC (with its own conversions,
/// deprecations and `TypeError`s for a value that isn't a string).
pub struct PhpHashHmac;

/// The algorithms `hash_hmac_algos()` answers when PHP has no such function.
const NEUTRAL_ALGOS: [&[u8]; 3] = [b"md5", b"sha1", b"sha256"];

impl HashHmac for PhpHashHmac {
    fn algos(&self) -> Result<Vec<Vec<u8>>, UserError> {
        not_parked()?;
        if !exists("hash_hmac_algos") {
            return Ok(NEUTRAL_ALGOS.iter().map(|a| a.to_vec()).collect());
        }
        Ok(match rust_value(&call_php("hash_hmac_algos", &[])?)? {
            PhpValue::Array(items) => items.iter().map(|(_, v)| to_php_string(v)).collect(),
            _ => Vec::new(),
        })
    }

    fn hmac(&self, algo: &[u8], data: &PhpValue, key: &PhpValue) -> Result<PhpValue, UserError> {
        rust_value(&call_php(
            "hash_hmac",
            &[string(algo), php_value(data)?, php_value(key)?],
        )?)
    }
}

/// link-template.php's `admin_url()` and functions.php's `wp_get_referer()`; `''` and `false` when they aren't
/// declared.
pub struct PhpRedirects;

impl Redirects for PhpRedirects {
    fn admin_url(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or("admin_url", &[], word(""))?)
    }

    fn referer(&self) -> Result<PhpValue, UserError> {
        rust_value(&call_or("wp_get_referer", &[], Value::Bool(false))?)
    }

    /// `wp_redirect( $location ); exit;` through the private `SpeedySpec\WpUsers\Php\redirect_exit()`: the real
    /// `wp_redirect()`, so its filters run and a callback that throws (as a test's `x_redirect_by` stop does) is
    /// rethrown. `Some(Stop)` once PHP unwinds for the `exit`; `None` when `wp_redirect()` isn't declared.
    fn redirect(&self, location: &PhpValue) -> Result<Option<Stop>, UserError> {
        not_parked()?;
        if !exists("wp_redirect") {
            return Ok(None);
        }
        match crate::codec::php(
            &format!("{}redirect_exit", crate::codec::HELPERS),
            &[php_value(location)?],
        ) {
            Ok(_) => Ok(None),
            Err(Thrown(None)) => Ok(Some(Stop)),
            Err(thrown) => Err(failed(thrown)),
        }
    }

    fn set_url_scheme(&self, url: &PhpValue, scheme: &PhpValue) -> Result<PhpValue, UserError> {
        not_parked()?;
        if !exists("set_url_scheme") {
            return Ok(url.clone());
        }
        rust_value(&call_php(
            "set_url_scheme",
            &[php_value(url)?, php_value(scheme)?],
        )?)
    }

    fn nocache_headers(&self) -> Result<(), UserError> {
        call_or("nocache_headers", &[], Value::Null).map(|_| ())
    }

    fn force_ssl_admin(&self) -> Result<bool, UserError> {
        Ok(truthy(&call_or(
            "force_ssl_admin",
            &[],
            Value::Bool(false),
        )?))
    }
}

/// How a failed referer check ends the request: functions.php's `wp_nonce_ays()` and `wp_die()`, load.php's
/// `wp_doing_ajax()`, and PHP's `die` (`SpeedySpec\WpUsers\Php\stop()`). Undeclared, `wp_nonce_ays()` and `wp_die()`
/// fall back to `die`, and `wp_doing_ajax()` to `false`.
pub struct PhpDie;

impl PhpDie {
    /// Calls `function`, a stop. When PHP unwinds (`die` ran) nothing is parked, and the error only ends the rule:
    /// the engine holds PHP's exit until the native returns, and throws nothing over it, so the native that reached
    /// the stop throws nothing. The stop is the engine's, scoped to its own unwinding: once PHP has ended the request,
    /// shutdown functions and destructors get every error as PHP raises it.
    fn stop(&self, function: &str, args: &[Value]) -> Result<(), UserError> {
        not_parked()?;
        match crate::codec::php(function, args) {
            Ok(_) => Ok(()),
            Err(Thrown(None)) => Err(UserError::Thrown {
                class: "Error".into(),
                message: "PHP stopped the request".into(),
            }),
            Err(thrown) => Err(failed(thrown)),
        }
    }

    fn die_with(&self, status: Value) -> Result<(), UserError> {
        self.stop(&format!("{}stop", crate::codec::HELPERS), &[status])
    }
}

impl Die for PhpDie {
    fn nonce_ays(&self, action: &HookValue) -> Result<(), UserError> {
        if !exists("wp_nonce_ays") {
            return self.die_with(Value::Int(0));
        }
        self.stop("wp_nonce_ays", &[live(action)?])
    }

    fn wp_die(&self, message: &PhpValue, status: i64) -> Result<(), UserError> {
        if !exists("wp_die") {
            return self.die_with(php_value(message)?);
        }
        // RC2's call is `wp_die( -1, 403 )`: the status as the title, which wp_die() reads as the response code.
        self.stop("wp_die", &[php_value(message)?, Value::Int(status)])
    }

    fn die(&self, status: &PhpValue) -> Result<(), UserError> {
        self.die_with(php_value(status)?)
    }

    fn doing_ajax(&self) -> Result<bool, UserError> {
        Ok(truthy(&call_or("wp_doing_ajax", &[], Value::Bool(false))?))
    }
}

/// The Secrets API's store when nothing is bound at `SECRETS_STORE`: every call is `Unavailable`, so the keys fail
/// closed.
pub struct UnboundSecretsStore;

const UNBOUND: &str = "no SecretsStore is bound";

impl SecretsStore for UnboundSecretsStore {
    fn get(&self, _: &Scope, _: &SecretName) -> Result<Option<Secret>, SecretsError> {
        Err(SecretsError::Unavailable(UNBOUND.into()))
    }

    fn get_or_create(
        &self,
        _: &Scope,
        _: &SecretName,
        _: &dyn Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError>,
    ) -> Result<Secret, SecretsError> {
        Err(SecretsError::Unavailable(UNBOUND.into()))
    }
}

/// A hook failure inside the Secrets API (a `speedyspec_secret_changed` callback's exception), parked for the native
/// to rethrow as the same object.
fn parked<T>(result: Result<T, SecretsError>) -> Result<T, SecretsError> {
    if let Err(SecretsError::Hook(error)) = &result {
        park_hook(error);
    }
    result
}

impl SecretsStore for Resolved<dyn SecretsStore> {
    fn get(&self, scope: &Scope, name: &SecretName) -> Result<Option<Secret>, SecretsError> {
        parked(self.port().get(scope, name))
    }

    fn get_or_create(
        &self,
        scope: &Scope,
        name: &SecretName,
        generate: &dyn Fn() -> Result<Zeroizing<Vec<u8>>, SecretsError>,
    ) -> Result<Secret, SecretsError> {
        parked(self.port().get_or_create(scope, name, generate))
    }
}

impl SaltSource for Resolved<dyn SaltSource> {
    fn wp_salt(&self, scheme: &HookValue) -> Result<HookValue, UserError> {
        self.port().wp_salt(scheme)
    }
}

impl KeyedHasher for Resolved<dyn KeyedHasher> {
    fn wp_hash(
        &self,
        data: &HookValue,
        scheme: &HookValue,
        algo: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.port().wp_hash(data, scheme, algo)
    }
}

impl NonceTick for Resolved<dyn NonceTick> {
    fn wp_nonce_tick(&self, action: &HookValue) -> Result<HookValue, UserError> {
        self.port().wp_nonce_tick(action)
    }
}

impl NonceCreator for Resolved<dyn NonceCreator> {
    fn wp_create_nonce(&self, action: &HookValue) -> Result<HookValue, UserError> {
        self.port().wp_create_nonce(action)
    }
}

impl NonceVerifier for Resolved<dyn NonceVerifier> {
    fn wp_verify_nonce(
        &self,
        nonce: &HookValue,
        action: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.port().wp_verify_nonce(nonce, action)
    }
}

impl AdminRefererCheck for Resolved<dyn AdminRefererCheck> {
    fn check_admin_referer(
        &self,
        action: &HookValue,
        query_arg: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.port().check_admin_referer(action, query_arg)
    }
}

impl AjaxRefererCheck for Resolved<dyn AjaxRefererCheck> {
    fn check_ajax_referer(
        &self,
        action: &HookValue,
        query_arg: &HookValue,
        stop: &HookValue,
    ) -> Result<HookValue, UserError> {
        self.port().check_ajax_referer(action, query_arg, stop)
    }
}

impl SessionTokenSource for Resolved<dyn SessionTokenSource> {
    fn token(&self) -> Result<PhpValue, UserError> {
        self.port().token()
    }
}

impl HashHmac for Resolved<dyn HashHmac> {
    fn algos(&self) -> Result<Vec<Vec<u8>>, UserError> {
        self.port().algos()
    }

    fn hmac(&self, algo: &[u8], data: &PhpValue, key: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().hmac(algo, data, key)
    }
}

impl Redirects for Resolved<dyn Redirects> {
    fn admin_url(&self) -> Result<PhpValue, UserError> {
        self.port().admin_url()
    }

    fn referer(&self) -> Result<PhpValue, UserError> {
        self.port().referer()
    }

    fn redirect(&self, location: &PhpValue) -> Result<Option<Stop>, UserError> {
        self.port().redirect(location)
    }

    fn set_url_scheme(&self, url: &PhpValue, scheme: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().set_url_scheme(url, scheme)
    }

    fn nocache_headers(&self) -> Result<(), UserError> {
        self.port().nocache_headers()
    }

    fn force_ssl_admin(&self) -> Result<bool, UserError> {
        self.port().force_ssl_admin()
    }
}

impl Die for Resolved<dyn Die> {
    fn nonce_ays(&self, action: &HookValue) -> Result<(), UserError> {
        self.port().nonce_ays(action)
    }

    fn wp_die(&self, message: &PhpValue, status: i64) -> Result<(), UserError> {
        self.port().wp_die(message, status)
    }

    fn die(&self, status: &PhpValue) -> Result<(), UserError> {
        self.port().die(status)
    }

    fn doing_ajax(&self) -> Result<bool, UserError> {
        self.port().doing_ajax()
    }
}

impl Keys for Resolved<dyn Keys> {
    fn salt(&self, scheme: &str) -> Result<Redacted, UserError> {
        self.port().salt(scheme)
    }

    fn hash(&self, data: &[u8], scheme: &str, algo: &str) -> Result<String, UserError> {
        self.port().hash(data, scheme, algo)
    }

    fn available(&self) -> Result<bool, UserError> {
        self.port().available()
    }
}

impl Nonces for Resolved<dyn Nonces> {
    fn create(&self, action: &str) -> String {
        self.port().create(action)
    }

    fn verify(&self, nonce: &str, action: &str) -> Option<u8> {
        self.port().verify(nonce, action)
    }
}

/// `$_REQUEST[ $key ]`, for [`crate::write_adapters::PhpRequestValues`].
pub(crate) fn request_value(key: &str) -> Result<Value, UserError> {
    call_helper("request_value", &[word(key)])
}

/// `constant( $name )` when it is defined, for [`crate::adapters::PhpConstants`].
pub(crate) fn constant_value(name: &str) -> Result<Value, UserError> {
    call_helper("constant_value", &[word(name)])
}
