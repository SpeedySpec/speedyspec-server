//! [`PhpFormHooks`]: the user forms' hooks `ShellHooks` cannot fire, in PHP: the two actions WordPress fires by
//! reference (`do_action_ref_array()`), read back after their callbacks ran, and the multisite Add User form's filter
//! swaps (`has_filter()`, `add_filter()`, `remove_filter()`).
//!
//! The values cross through a global the PHP snippet takes and unsets at once. A callback that dies or throws is
//! [`ShellFailure`], also reported to the write running it ([`crate::write_scope::report`]).
//!
//! Pattern: Adapter (the users routes' `FormHooks` port over PHP).

use std::cell::RefCell;

use speedyspec_admin_contracts::Interrupted;
use speedyspec_admin_shell::ShellFailure;
use speedyspec_admin_users::{FormErrors, FormFilter, FormHooks};
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_php::native::NativeError;
use speedyspec_php_serialize::{PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_users_contracts::Redacted;

use crate::classic::die::Interception;
use crate::wp::{call, error_log, php_bytes, text_of, truthy};

/// The global a snippet reads its input from.
const INPUT: &str = "_ss_admin_form_hook";

/// The native filter answering the text of [`FormFilter::Text`].
pub(crate) const TEXT_FILTER: &str = "_ss_admin_form_filter_text";

thread_local! {
    /// The text [`TEXT_FILTER`] answers while it is hooked.
    static TEXT: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// [`TEXT_FILTER`]: the swapped-in text, else the value it was given.
pub(crate) fn filter_text(args: &[Php]) -> Result<Php, NativeError> {
    Ok(TEXT.with(|text| match &*text.borrow() {
        Some(text) => Php::Str(text.clone()),
        None => args.first().cloned().unwrap_or(Php::Null),
    }))
}

/// `do_action_ref_array( 'check_passwords', … )`, the passwords read back.
const CHECK_PASSWORDS: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$pass1 = $in[1];
$pass2 = $in[2];
do_action_ref_array( 'check_passwords', array( $in[0], &$pass1, &$pass2 ) );
return array( (string) $pass1, (string) $pass2 );";

/// `do_action_ref_array( 'user_profile_update_errors', … )`, the `WP_Error` and the `stdClass` read back.
const PROFILE_UPDATE_ERRORS: &str = "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$errors = new WP_Error();
foreach ( $in['errors'] as $error ) {
	$errors->add( $error[0], $error[1], null === $error[2] ? '' : array( 'form-field' => $error[2] ) );
}
$user = (object) $in['user'];
do_action_ref_array( 'user_profile_update_errors', array( &$errors, (bool) $in['update'], &$user ) );
$out = array();
if ( is_wp_error( $errors ) ) {
	foreach ( $errors->get_error_codes() as $code ) {
		$data  = $errors->get_error_data( $code );
		$field = is_array( $data ) && isset( $data['form-field'] ) && is_string( $data['form-field'] ) ? $data['form-field'] : null;
		foreach ( $errors->get_error_messages( $code ) as $message ) {
			$out[] = array( (string) $code, (string) $message, $field );
		}
	}
}
return array( 'errors' => $out, 'user' => is_object( $user ) ? get_object_vars( $user ) : (array) $user );";

/// The user forms' hooks, in PHP.
pub struct PhpFormHooks;

/// Runs `code` with `input` in [`INPUT`] (`$GLOBALS['_ss_admin_form_hook']`, which `code` reads and unsets),
/// `wp_die()` intercepted, as a guarded call runs plugin code. Shared with the privacy steps' helpers.
pub(crate) fn run(name: &str, input: Php, code: &str) -> Result<Php, ShellFailure> {
    run_intercepting(name, input, code, false)
}

/// [`run`], and with `redirects` also `wp_redirect()` intercepted: a redirect throws before the `exit` that usually
/// follows it could end the script, and is answered as an exception ([`ShellFailure::Thrown`], its location logged).
pub(crate) fn run_intercepting(
    name: &str,
    input: Php,
    code: &str,
    redirects: bool,
) -> Result<Php, ShellFailure> {
    if crate::exit_answer::exiting() {
        return Err(ShellFailure::Thrown {
            detail: format!("{name}: the request is exiting"),
        });
    }
    let die = Interception::begin(redirects).ok();
    let result = speedyspec_php::set_global(INPUT, &input)
        .and_then(|_| speedyspec_php::eval(&format!("speedyspec://admin/{name}"), code));
    let died = die.as_ref().and_then(Interception::take_with_response);
    drop(die);
    let (failure, response) = match (result, died) {
        (Ok(value), None) => return Ok(value),
        (_, Some((Interrupted::Died { message, status }, response))) => {
            (ShellFailure::Died { message, status }, response)
        }
        (_, Some((other, _))) => (thrown(format!("{name} was interrupted: {other:?}")), 0),
        (Err(err), None) => (thrown(format!("{name} failed: {err:?}")), 0),
    };
    crate::write_scope::report(&failure, response);
    Err(failure)
}

fn thrown(detail: String) -> ShellFailure {
    error_log(&format!("speedyspec admin users: {detail}"));
    ShellFailure::Thrown { detail }
}

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

fn bytes(bytes: &[u8]) -> Php {
    match std::str::from_utf8(bytes) {
        Ok(text) => s(text),
        Err(_) => Php::Bytes(bytes.to_vec()),
    }
}

/// The array item at `index`, or `Null`.
fn item(items: &[(Key, Php)], key: &Key) -> Php {
    items
        .iter()
        .find(|(k, _)| k == key)
        .map_or(Php::Null, |(_, v)| v.read().into_owned())
}

fn array(value: &Php) -> Vec<(Key, Php)> {
    match value.read().into_owned() {
        Php::Array(items) => items,
        _ => Vec::new(),
    }
}

impl FormHooks for PhpFormHooks {
    fn check_passwords(
        &self,
        login: &str,
        pass1: &Redacted,
        pass2: &Redacted,
    ) -> Result<(Redacted, Redacted), ShellFailure> {
        let input = Php::Array(vec![
            (Key::Int(0), s(login)),
            (Key::Int(1), bytes(pass1.expose())),
            (Key::Int(2), bytes(pass2.expose())),
        ]);
        let out = array(&run("check-passwords", input, CHECK_PASSWORDS)?);
        Ok((
            Redacted::new(php_bytes(&item(&out, &Key::Int(0)))),
            Redacted::new(php_bytes(&item(&out, &Key::Int(1)))),
        ))
    }

    fn profile_update_errors(
        &self,
        errors: &FormErrors,
        update: bool,
        user: &PhpValue,
    ) -> Result<(FormErrors, PhpValue), ShellFailure> {
        let list = errors
            .0
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let field = e.field.as_deref().map_or(Php::Null, s);
                (
                    Key::Int(i as i64),
                    Php::Array(vec![
                        (Key::Int(0), s(&e.code)),
                        (Key::Int(1), s(&e.message)),
                        (Key::Int(2), field),
                    ]),
                )
            })
            .collect();
        let input = Php::Array(vec![
            (Key::Str("errors".into()), Php::Array(list)),
            (Key::Str("update".into()), Php::Bool(update)),
            (Key::Str("user".into()), to_hook_value(user)),
        ]);
        let out = array(&run("profile-update-errors", input, PROFILE_UPDATE_ERRORS)?);
        let mut back = FormErrors::default();
        for (_, error) in array(&item(&out, &Key::Str("errors".into()))) {
            let error = array(&error);
            let field = match item(&error, &Key::Int(2)) {
                Php::Null => None,
                other => Some(text_of(&other)),
            };
            back.add(
                &text_of(&item(&error, &Key::Int(0))),
                text_of(&item(&error, &Key::Int(1))),
                field.as_deref(),
            );
        }
        let user = from_hook_value(&item(&out, &Key::Str("user".into()))).map_err(|e| {
            thrown(format!(
                "user_profile_update_errors left a user that cannot be read: {e:?}"
            ))
        })?;
        Ok((back, user))
    }

    fn has_filter(&self, hook: &str, callback: &str) -> bool {
        if crate::exit_answer::exiting() {
            return false;
        }
        call("has_filter", &[s(hook), s(callback)]).is_ok_and(|v| truthy(&v))
    }

    fn add_filter(&self, hook: &str, filter: &FormFilter) {
        if crate::exit_answer::exiting() {
            return;
        }
        let callback = match filter {
            FormFilter::ReturnFalse => "__return_false",
            FormFilter::Text(text) => {
                TEXT.with(|t| *t.borrow_mut() = Some(text.clone()));
                TEXT_FILTER
            }
        };
        let _ = call("add_filter", &[s(hook), s(callback)]);
    }

    fn remove_filter(&self, hook: &str, filter: &FormFilter) {
        let callback = match filter {
            FormFilter::ReturnFalse => "__return_false",
            FormFilter::Text(_) => {
                TEXT.with(|t| *t.borrow_mut() = None);
                TEXT_FILTER
            }
        };
        if crate::exit_answer::exiting() {
            return;
        }
        let _ = call("remove_filter", &[s(hook), s(callback)]);
    }
}
