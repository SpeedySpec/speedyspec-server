//! The answer builders of the content routes (`wp_admin_{post,term,comment}_answer_builders()` and
//! `wp_admin_{post,term,comment}_answer()`): the family's core map (screen => builder) through its filter, the
//! entries that can run kept, and the builder for a screen run.
//!
//! The core builders are Rust, so no PHP function of their name exists: an entry naming a core builder is kept as the
//! reference's `is_callable` keeps it, and building it answers [`BuiltAnswer::Core`] for the route to run in Rust.
//! Any other entry is a plugin's PHP callable: kept when `is_callable`, run with `call_user_func( $builder, $args )`
//! and its result cast `(array)`.
//!
//! The filter and a plugin's builder run guarded: a `wp_die()` inside answers WordPress's JSON die error and an
//! exception its fatal error, and either is reported to the die capture or write scope the route runs it in, which
//! then answers its own error as the reference's `_wp_admin_die_as_error()` does.
//!
//! Patterns: Adapter ([`PhpContentAnswerBuilders`] behind the `AnswerBuilders` port); Strategy (the builder per screen, a
//! Rust core builder or a plugin's PHP callable).

use speedyspec_admin_contracts::{
    AdminError, AnswerBuilders, AnswerFamily, BuiltAnswer, CoreBuilder,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::{Key, Value};
use speedyspec_operation_contracts::Value as Neutral;

use crate::convert::{from_php, to_php};
use crate::php_array::{key_of_str, key_text};
use crate::shell::guarded;
use crate::wp::{is_callable, object_vars};

/// The message of WordPress's fatal error.
const CRITICAL_ERROR: &str = "There has been a critical error on this website.";

/// The answer builders, over PHP's filters and callables.
#[derive(Clone, Copy, Debug, Default)]
pub struct PhpContentAnswerBuilders;

/// What plugin code's failure answers outside a die capture: a `wp_die()` as WordPress's JSON die handler answers it
/// (`wp_die`, its message and status), an exception as WordPress's fatal error handler does (500
/// `internal_server_error`).
fn failed(failure: ShellFailure) -> AdminError {
    match failure {
        ShellFailure::Died { message, status } => AdminError::Handler {
            code: "wp_die".to_owned(),
            message,
            status,
        },
        ShellFailure::Thrown { .. } => AdminError::Handler {
            code: "internal_server_error".to_owned(),
            message: crate::wp::translate(CRITICAL_ERROR)
                .unwrap_or_else(|_| CRITICAL_ERROR.to_owned()),
            status: 500,
        },
    }
}

/// PHP's `(array) $value`: an array as it is, an object's properties, `null` empty, any other value its one item.
fn as_array(value: &Value) -> Vec<(Key, Value)> {
    match &*value.read() {
        Value::Array(items) => items.clone(),
        Value::Null => Vec::new(),
        Value::Opaque(_) => object_vars(value).unwrap_or_default(),
        other => vec![(Key::Int(0), other.clone())],
    }
}

/// The core builder `builder` names, when it is a string naming one of `core`'s functions.
fn core_function(builder: &Value, core: &[CoreBuilder]) -> Option<&'static str> {
    match &*builder.read() {
        Value::Str(name) => core
            .iter()
            .find(|entry| entry.function == name)
            .map(|entry| entry.function),
        _ => None,
    }
}

/// `array_filter( (array) apply_filters( $family_filter, $core_map ), 'is_callable' )`, a core builder's name kept.
fn builders(family: AnswerFamily, core: &[CoreBuilder]) -> Result<Vec<(Key, Value)>, AdminError> {
    let map = Value::Array(
        core.iter()
            .map(|entry| {
                (
                    key_of_str(entry.screen),
                    Value::Str(entry.function.to_owned()),
                )
            })
            .collect(),
    );
    let filtered = guarded(
        "apply_filters",
        &[Value::Str(family.filter().to_owned()), map],
    )
    .map_err(failed)?;
    Ok(as_array(&filtered)
        .into_iter()
        .filter(|(_, builder)| {
            core_function(builder, core).is_some() || is_callable(builder).unwrap_or(false)
        })
        .collect())
}

/// `(array) call_user_func( $builder, $args )`, as a neutral value: an empty array is an empty list (`[]` in JSON).
fn call_builder(builder: &Value, args: &Neutral) -> Result<Neutral, AdminError> {
    let answer = guarded("call_user_func", &[builder.clone(), to_php(args)]).map_err(failed)?;
    let items = as_array(&answer);
    Ok(if items.is_empty() {
        Neutral::List(Vec::new())
    } else {
        from_php(&Value::Array(items))
    })
}

impl AnswerBuilders for PhpContentAnswerBuilders {
    fn screens(
        &self,
        family: AnswerFamily,
        core: &[CoreBuilder],
    ) -> Result<Vec<String>, AdminError> {
        Ok(builders(family, core)?
            .iter()
            .map(|(screen, _)| key_text(screen))
            .collect())
    }

    fn build(
        &self,
        family: AnswerFamily,
        core: &[CoreBuilder],
        screen: &str,
        fallback: &'static str,
        args: &Neutral,
    ) -> Result<BuiltAnswer, AdminError> {
        let builders = builders(family, core)?;
        let Some(builder) = builders
            .iter()
            .find(|(key, _)| key_text(key) == screen)
            .map(|(_, builder)| builder)
        else {
            // `$builders[ $screen ] ?? $fallback`: the route's own core builder.
            return Ok(BuiltAnswer::Core(fallback));
        };
        if let Some(function) = core_function(builder, core) {
            return Ok(BuiltAnswer::Core(function));
        }
        call_builder(builder, args).map(BuiltAnswer::Plugin)
    }
}
