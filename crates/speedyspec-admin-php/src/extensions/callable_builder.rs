//! [`PhpAnswerBuilders`]: the `wp_admin_{plugin,theme}_answer_builders` filters in PHP, and [`PhpCallableBuilder`], a
//! PHP callable a plugin added there as a `ScreenPartBuilder`.

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::Interrupted;
use speedyspec_admin_extensions::{
    AnswerBuilders, BuilderEntry, BuilderFamily, ExtError, ScreenPartBuilder,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_operation_contracts::Value;
use speedyspec_php::Callable;

use super::thrown_error;
use crate::classic::capture::{exit_pending, log_failure, ob_level, php, unwind_to};
use crate::classic::die::Interception;
use crate::convert::from_php;
use crate::exit_answer::{exiting, note_exiting};
use crate::php_array::{key_of_str, key_text};
use crate::shell::guarded;
use crate::wp::{is_callable, is_string, object_vars, text_of};

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// The builders filters, in PHP (Adapter): the defaults go in as `screen => marker`, and what comes back is cast to
/// an array and kept where it is callable (`array_filter( (array) $builders, 'is_callable' )`). A default's marker
/// is kept as that default, wherever it is listed; a PHP callable is a [`PhpCallableBuilder`]; anything else (a
/// number, a string naming no function, another family's marker) is dropped. After an `exit` (the script is ending)
/// nothing calls into PHP and no builder is listed.
pub struct PhpAnswerBuilders;

impl AnswerBuilders for PhpAnswerBuilders {
    fn filtered(
        &self,
        family: BuilderFamily,
        defaults: &[&str],
    ) -> Result<Vec<(String, BuilderEntry)>, ShellFailure> {
        if exiting() {
            return Ok(Vec::new());
        }
        let builders = Php::Array(
            defaults
                .iter()
                .map(|screen| (key_of_str(screen), s(&family.marker(screen))))
                .collect(),
        );
        let filtered = guarded("apply_filters", &[s(family.filter()), builders])?;
        let mut kept = Vec::new();
        for (key, value) in array_cast(&filtered) {
            let screen = key_text(&key);
            if is_string(&value)
                && let Some(default) = family.default_of(&text_of(&value), defaults)
            {
                kept.push((screen, BuilderEntry::Default(default.to_owned())));
            } else if is_callable(&value).unwrap_or(false) {
                kept.push((
                    screen,
                    BuilderEntry::Callable(Rc::new(PhpCallableBuilder::new(value))),
                ));
            }
        }
        Ok(kept)
    }
}

/// `(array) $value`: an array's items, an object's properties, `[]` for `null`, `[ $value ]` for a scalar.
fn array_cast(value: &Php) -> Vec<(Key, Php)> {
    match value.read().into_owned() {
        Php::Null => Vec::new(),
        Php::Array(items) => items,
        object @ Php::Opaque(_) => object_vars(&object).unwrap_or_default(),
        scalar => vec![(Key::Int(0), scalar)],
    }
}

/// A PHP callable a plugin listed for a screen (Adapter): called with `( $item, $query )` as the reference calls it,
/// its answer cast to an array (`(array) call_user_func( $builder, $item, $query )`).
///
/// What it prints is discarded. A `wp_die()` inside it answers as WordPress's JSON die handler does (`wp_die`, its
/// message and status); a PHP `Error` that escapes is [`ExtError::php_error`], any other throwable
/// [`ExtError::php_exception`] (`thrown_error()`); an `exit` ends the script, and nothing calls into PHP after it.
pub struct PhpCallableBuilder {
    callable: Callable,
}

impl PhpCallableBuilder {
    pub fn new(callable: Php) -> Self {
        PhpCallableBuilder {
            callable: Callable::new(callable),
        }
    }
}

impl ScreenPartBuilder for PhpCallableBuilder {
    fn build(
        &self,
        item: &str,
        query: &BTreeMap<String, String>,
    ) -> Result<IndexMap<String, Value>, ExtError> {
        let not_run = || ExtError::php_error("the answer builder could not run");
        // Unintercepted, a die would end the request: the builder does not run.
        let Some(level) = ob_level().filter(|_| !exiting()) else {
            return Err(not_run());
        };
        let die = Interception::begin(false).map_err(|_| not_run())?;
        if php("ob_start", &[]).is_err() {
            return Err(not_run());
        }
        let query = Php::Array(query.iter().map(|(k, v)| (key_of_str(k), s(v))).collect());
        let result = self.callable.call(&[s(item), query]);
        if exit_pending() {
            // The script is ending: the exit path answers; PHP refuses to run.
            note_exiting();
            return Err(ExtError::php_error("the answer builder exited"));
        }
        unwind_to(level);
        let interrupted = die.take();
        drop(die);
        match (interrupted, result) {
            (Some(Interrupted::Died { message, status }), _) => {
                Err(ExtError::new("wp_die", message, status))
            }
            // A failure that is not a throwable keeps its detail out of the answer: it is only logged (`WP_DEBUG`).
            (_, Err(failure)) => Err(thrown_error(&failure).unwrap_or_else(|| {
                log_failure(b"the answer builder", &failure);
                ExtError::php_error("the answer builder failed")
            })),
            (_, Ok(part)) => Ok(array_cast(&part)
                .iter()
                .map(|(key, value)| (key_text(key), from_php(value)))
                .collect()),
        }
    }
}
