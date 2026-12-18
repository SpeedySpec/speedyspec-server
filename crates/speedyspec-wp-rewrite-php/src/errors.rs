//! How a failure leaves a native function: a PHP exception it carries is rethrown unchanged, as it would have left
//! WordPress's function; anything else is a `RuntimeException`.

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_wp_rewrite::RewriteError;

/// A failure with no PHP exception behind it, as a `RuntimeException`.
pub(crate) fn fail(err: impl std::fmt::Display) -> NativeError {
    NativeError::throw("RuntimeException", err.to_string())
}

/// A rewrite failure: the PHP exception it carries as its cause is rethrown unchanged; anything else is [`fail`].
pub(crate) fn rewrite_error(err: RewriteError) -> NativeError {
    match err
        .cause
        .as_ref()
        .and_then(|cause| cause.downcast_ref::<Value>())
    {
        Some(exception) => NativeError::Rethrow(exception.clone()),
        None => fail(err.message),
    }
}

/// A PHP call; an exception it throws is rethrown unchanged, as it would have propagated through WordPress's function.
pub(crate) fn php_call(callable: &Value, args: &[Value]) -> Result<Value, NativeError> {
    speedyspec_php::call_catching(callable, args).map_err(|failure| match failure.exception {
        Some(exception) => NativeError::Rethrow(exception),
        None => fail(format!("{:?}", failure.error)),
    })
}
