//! The native classes: `SpeedySpec\Secrets\Secret` and `SpeedySpec\Secrets\SecretVersion`.
//!
//! `Secret` mirrors the proposal's `WP_Secret`
//! ([proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/),
//! [Trac #66187](https://core.trac.wordpress.org/ticket/66187)): `reveal()` and `fingerprint()`, and string and debug
//! forms that never show the value. It differs in where the value lives: the object is a native one whose plaintext
//! is Rust memory, zeroized when the object is freed, so `var_export()`, an `(array)` cast or reflection find no
//! property holding it; only `reveal()` copies it into PHP. PHP cannot construct, clone or serialize one.
//! `SecretVersion` mirrors the proposal's CURRENT and PREVIOUS versions as class constants.

use std::collections::HashMap;

use ext_php_rs::boxed::ZBox;
use ext_php_rs::builders::ClassBuilder;
use ext_php_rs::class::RegisteredClass;
use ext_php_rs::exception::{PhpException, PhpResult};
use ext_php_rs::flags::ClassFlags;
use ext_php_rs::prelude::*;
use ext_php_rs::types::{ZendClassObject, ZendHashTable, ZendStr, Zval};
use ext_php_rs::zend::ClassEntry;
use speedyspec_secrets_contracts::Zeroizing;

/// `LogicException( $message )`, or `Exception` when the class can't be found.
fn logic(message: &str) -> PhpException {
    match ClassEntry::try_find("LogicException") {
        Some(ce) => PhpException::new(message.into(), 0, ce),
        None => PhpException::from_message(message.into()),
    }
}

/// `final class SpeedySpec\Secrets\Secret`: a secret's value, which never prints.
///
/// Mirrors the proposal's `WP_Secret`
/// ([proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/),
/// [Trac #66187](https://core.trac.wordpress.org/ticket/66187)). It differs in that the value is native memory,
/// zeroized when the object is freed, and the class can't be constructed, cloned or serialized from PHP.
#[php_class]
#[php(name = "SpeedySpec\\Secrets\\Secret")]
#[php(flags = ClassFlags::Final)]
pub struct PhpSecret {
    value: Zeroizing<Vec<u8>>,
    fingerprint: String,
}

impl PhpSecret {
    /// A `Secret` object holding `value`.
    pub(crate) fn object(
        value: Zeroizing<Vec<u8>>,
        fingerprint: String,
    ) -> ZBox<ZendClassObject<PhpSecret>> {
        ZendClassObject::new(PhpSecret { value, fingerprint })
    }
}

#[php_impl]
impl PhpSecret {
    /// The plaintext, copied once, straight from the zeroizing buffer into a PHP string.
    pub fn reveal(&self) -> Zval {
        let mut zv = Zval::new();
        zv.set_zend_string(ZendStr::new(self.value.as_slice(), false));
        zv
    }

    /// A keyed hash of the value (16 hex characters), safe to log or compare.
    pub fn fingerprint(&self) -> String {
        self.fingerprint.clone()
    }

    /// `[secret {fingerprint}]`.
    #[php(name = "__toString")]
    pub fn to_php_string(&self) -> String {
        format!("[secret {}]", self.fingerprint)
    }

    /// `['fingerprint' => …]`, for `var_dump()` and `print_r()`.
    #[php(name = "__debugInfo")]
    pub fn debug_info(&self) -> HashMap<String, String> {
        HashMap::from([("fingerprint".to_owned(), self.fingerprint.clone())])
    }

    /// Always throws `LogicException`: a secret is never serialized. `serialize()` refuses the class before it
    /// gets here.
    #[php(name = "__serialize")]
    pub fn php_serialize(&self) -> PhpResult<Vec<String>> {
        Err(logic("A secret cannot be serialized."))
    }

    /// Always throws `LogicException`: a secret is never unserialized.
    #[php(name = "__unserialize")]
    pub fn php_unserialize(&self, _data: &ZendHashTable) -> PhpResult<()> {
        Err(logic("A secret cannot be unserialized."))
    }
}

/// `final class SpeedySpec\Secrets\SecretVersion`: which version of a secret to read.
///
/// Mirrors the proposal's CURRENT and PREVIOUS versions
/// ([proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/),
/// [Trac #66187](https://core.trac.wordpress.org/ticket/66187)); SpeedySpec names the class.
#[php_class]
#[php(name = "SpeedySpec\\Secrets\\SecretVersion")]
#[php(flags = ClassFlags::Final)]
pub struct PhpSecretVersion {}

#[php_impl]
impl PhpSecretVersion {
    /// The value set last.
    pub const CURRENT: &'static str = "current";
    /// The value it replaced, kept for rotation.
    pub const PREVIOUS: &'static str = "previous";
}

/// Registers `T` at module startup, as `ModuleBuilder::class` does (the module itself is speedyspec-php's).
fn register<T: RegisteredClass>() -> Result<(), String> {
    let mut builder = ClassBuilder::new(T::CLASS_NAME);
    for (method, flags) in T::method_builders() {
        builder = builder.method(method, flags);
    }
    for (name, value, docs, flags) in T::constants() {
        builder = builder
            .dyn_constant(*name, *value, docs, *flags)
            .map_err(|e| e.to_string())?;
    }
    builder
        .flags(T::FLAGS)
        .object_override::<T>()
        .registration(|ce, arg_info| {
            T::get_metadata().set_ce(ce);
            T::get_metadata().set_arg_info(arg_info);
        })
        .docs(T::DOC_COMMENTS)
        .register()
        .map_err(|e| format!("registering {} failed: {e}", T::CLASS_NAME))
}

/// Registers both classes.
pub(crate) fn register_classes() -> Result<(), String> {
    register::<PhpSecretVersion>()?;
    register::<PhpSecret>()
}
