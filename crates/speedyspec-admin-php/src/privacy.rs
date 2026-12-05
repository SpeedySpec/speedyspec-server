//! The privacy routes' ports over PHP: [`AdminArea::privacy_ports`] builds `PrivacyPorts` from the container (every
//! area resolved with `optional_port`, `None` where nothing is bound), with the PHP adapter of the privacy routes'
//! own helpers ([`PhpPrivacyHelpers`]). The answer's list stays unbound until the People pages exist.
//!
//! Core's step filters, natively: while `PersonalDataPages` is bound, each request attaches its two page steps to the
//! page filters at priority 10, as admin-filters.php attaches `wp_privacy_process_personal_data_export_page()` and
//! `wp_privacy_process_personal_data_erasure_page()`, and core's exporters and erasers to the registration filters,
//! as default-filters.php registers them ([`request_start`]). A step the port ends (`StepEnded`) ends the request as
//! the PHP filter does, with `wp_send_json_error()`; a port's failure throws.
//!
//! Patterns: Adapter (each port over PHP); Service Locator, optional (the area ports).

use std::rc::Rc;

use speedyspec_admin_privacy::{
    PhpAnswer, PrivacyHelpers, PrivacyPorts, RegisteredCallback, Registration,
};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php::native::NativeError;
use speedyspec_wp_posts_contracts::{PostWrites, Posts};
use speedyspec_wp_privacy_contracts::{PersonalDataPages, PortError, RequestId, StepEnded};

use crate::convert::{from_php, to_php};
use crate::people_form::run;
use crate::php_array::{get, key_of_str, set};
use crate::shell::{PhpShellHelpers, PhpShellHooks};
use crate::wp::{call, php_int, text_of, truthy};
use crate::{AdminArea, PhpPrivacyStep, PhpWriteScope};

impl AdminArea {
    /// The privacy routes' ports for the current request: the areas resolved from the container (`None` where
    /// nothing is bound), the write-side adapters, and the PHP helpers and hooks. `identity` checks capabilities for
    /// the caller (the runtime's `user_can()`); `posts` and `post_writes` are the posts area's read and write use
    /// cases, which the runtime holds.
    pub fn privacy_ports(
        &self,
        identity: Rc<dyn Identity>,
        posts: Rc<dyn Posts>,
        post_writes: Option<Rc<dyn PostWrites>>,
    ) -> PrivacyPorts {
        use speedyspec_wp_privacy_contracts as privacy;
        use speedyspec_wp_users_contracts as users;

        let container = &self.state.container;
        macro_rules! port {
            ($t:ty, $key:expr) => {
                speedyspec_admin::optional_port::<$t>(container, $key)
                    .ok()
                    .flatten()
            };
        }
        let hosting = self.state.hosting.borrow().clone();
        // One helpers object behind every port, so a failure any of them meets is taken from `ShellHelpers`.
        let helpers =
            Rc::new(PhpShellHelpers::new(hosting).with_classic_admin(self.classic_admin()));
        PrivacyPorts {
            identity,
            helpers: helpers.clone(),
            hooks: Rc::new(PhpShellHooks),
            text: helpers.clone(),
            writes_scope: Rc::new(PhpWriteScope),
            step: Rc::new(PhpPrivacyStep),
            posts,
            post_writes,
            users: port!(dyn users::Users, users::USERS),
            requests: port!(dyn privacy::UserRequests, privacy::USER_REQUESTS),
            pages: port!(dyn privacy::PersonalDataPages, privacy::PERSONAL_DATA_PAGES),
            list: None,
            privacy_helpers: Rc::new(PhpPrivacyHelpers::new(helpers)),
        }
    }
}

/// The privacy routes' WordPress helpers, in PHP. A helper whose filters throw or die answers empty (or false); the
/// failure is kept by the shell's helpers, for `ShellHelpers::take_failure`.
pub struct PhpPrivacyHelpers {
    helpers: Rc<PhpShellHelpers>,
}

impl PhpPrivacyHelpers {
    /// The helpers, their failures kept by `helpers`.
    pub fn new(helpers: Rc<PhpShellHelpers>) -> Self {
        PhpPrivacyHelpers { helpers }
    }
}

/// `apply_filters( $hook, array() )` on a registration filter: `null` for no array, else each entry as
/// `[ key, false ]` (no array) or `[ key, true, friendly name as text or null, callback ]` (`0` none, `1` not
/// callable, `2` callable). The entries are kept, in order, for [`CALL_REGISTERED`].
const REGISTRATIONS: &str = "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
unset( $GLOBALS['_ss_admin_privacy_registered'] );
$registered = apply_filters( $in[0], array() );
if ( ! is_array( $registered ) ) {
	return null;
}
$GLOBALS['_ss_admin_privacy_registered'] = array_values( $registered );
$out = array();
foreach ( $registered as $key => $entry ) {
	if ( ! is_array( $entry ) ) {
		$out[] = array( $key, false );
		continue;
	}
	$name = null;
	if ( array_key_exists( $in[1], $entry ) ) {
		$name = is_array( $entry[ $in[1] ] ) ? 'Array' : (string) $entry[ $in[1] ];
	}
	$callback = array_key_exists( 'callback', $entry ) ? ( is_callable( $entry['callback'] ) ? 2 : 1 ) : 0;
	$out[] = array( $key, true, $name, $callback );
}
return $out;";

/// `call_user_func( $callback, $email, $page )` with the kept entry's callback (the entries then forgotten), the
/// answer as [`answer`] reads it.
const CALL_REGISTERED: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$registered = $GLOBALS['_ss_admin_privacy_registered'] ?? array();
unset( $GLOBALS['_ss_admin_privacy_registered'] );
$response = call_user_func( $registered[ $in[0] ]['callback'], $in[1], $in[2] );
if ( is_wp_error( $response ) ) {
	return array( false, implode( ' ', $response->get_error_messages() ) );
}
return array( true, $response );";

/// `apply_filters( $hook, ...$args )`, the answer as [`answer`] reads it.
const FILTER_STEP: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
$response = apply_filters( $in[0], ...$in[1] );
if ( is_wp_error( $response ) ) {
	return array( false, implode( ' ', $response->get_error_messages() ) );
}
return array( true, $response );";

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// The item `i` of a PHP list, or `null`.
fn item(value: &Php, i: i64) -> Php {
    match &*value.read() {
        Php::Array(items) => get(items, &Key::Int(i)).cloned().unwrap_or(Php::Null),
        _ => Php::Null,
    }
}

/// `[ true, $value ]` or `[ false, $messages ]`.
fn answer(out: &Php) -> PhpAnswer {
    if truthy(&item(out, 0)) {
        PhpAnswer::Value(from_php(&item(out, 1)))
    } else {
        PhpAnswer::WpError(text_of(&item(out, 1)))
    }
}

impl PrivacyHelpers for PhpPrivacyHelpers {
    fn is_email(&self, text: &str) -> bool {
        self.helpers.yes("is_email", &[Php::Str(text.to_owned())])
    }

    fn translate_plural(&self, single: &str, plural: &str, number: u64) -> String {
        self.helpers.text(
            "_n",
            &[
                Php::Str(single.to_owned()),
                Php::Str(plural.to_owned()),
                Php::Int(i64::try_from(number).unwrap_or(i64::MAX)),
            ],
        )
    }

    fn esc_html(&self, text: &str) -> String {
        self.helpers.text("esc_html", &[s(text)])
    }

    fn registrations(
        &self,
        hook: &str,
        name_key: &str,
    ) -> Result<Option<Vec<Registration>>, ShellFailure> {
        let input = crate::php_array::list(vec![s(hook), s(name_key)]);
        let out = run("privacy-registrations", input, REGISTRATIONS)?;
        let Php::Array(entries) = out.read().into_owned() else {
            return Ok(None);
        };
        Ok(Some(
            entries
                .iter()
                .map(|(_, entry)| {
                    let key = from_php(&item(entry, 0));
                    if !truthy(&item(entry, 1)) {
                        return Registration::NotArray { key };
                    }
                    let friendly_name = match item(entry, 2) {
                        Php::Null => None,
                        name => Some(text_of(&name)),
                    };
                    let callback = match php_int(&item(entry, 3)) {
                        2 => RegisteredCallback::Callable,
                        1 => RegisteredCallback::NotCallable,
                        _ => RegisteredCallback::Missing,
                    };
                    Registration::Entry {
                        key,
                        friendly_name,
                        callback,
                    }
                })
                .collect(),
        ))
    }

    fn call_registered(
        &self,
        index: usize,
        email: &str,
        page: i64,
    ) -> Result<PhpAnswer, ShellFailure> {
        let input = crate::php_array::list(vec![
            Php::Int(i64::try_from(index).unwrap_or(i64::MAX)),
            s(email),
            Php::Int(page),
        ]);
        Ok(answer(&run("privacy-callback", input, CALL_REGISTERED)?))
    }

    fn filter_step(&self, hook: &str, args: &[Value]) -> Result<PhpAnswer, ShellFailure> {
        let input = crate::php_array::list(vec![
            s(hook),
            crate::php_array::list(args.iter().map(to_php).collect()),
        ]);
        Ok(answer(&run("privacy-step-filter", input, FILTER_STEP)?))
    }
}

// ---- Core's step filters, natively --------------------------------------------------------------------------------

/// `wp_privacy_process_personal_data_export_page()`, over `PersonalDataPages`.
pub(crate) const EXPORT_PAGE_FILTER: &str = "_ss_admin_privacy_export_page";
/// `wp_privacy_process_personal_data_erasure_page()`, over `PersonalDataPages`.
pub(crate) const ERASURE_PAGE_FILTER: &str = "_ss_admin_privacy_erasure_page";
/// Core's exporters (`wp_register_*_personal_data_exporter()`), over `PersonalDataPages`.
pub(crate) const DEFAULT_EXPORTERS_FILTER: &str = "_ss_admin_privacy_default_exporters";
/// Core's erasers (`wp_register_comment_personal_data_eraser()`), over `PersonalDataPages`.
pub(crate) const DEFAULT_ERASERS_FILTER: &str = "_ss_admin_privacy_default_erasers";

/// The bound `PersonalDataPages`, if any.
fn pages(container: &Container) -> Option<Rc<dyn PersonalDataPages>> {
    use speedyspec_wp_privacy_contracts::PERSONAL_DATA_PAGES;
    speedyspec_admin::optional_port::<dyn PersonalDataPages>(container, PERSONAL_DATA_PAGES)
        .ok()
        .flatten()
}

/// The request started: with `PersonalDataPages` bound, core's exporters (at 1, where default-filters.php puts the
/// first of them, so they come before a plugin's at the default priority) and erasers (at 10) on the registration
/// filters, and core's two page steps on the page filters at 10 with all their arguments (admin-filters.php).
pub(crate) fn request_start(container: &Container) {
    let exists = call("function_exists", &[s("add_filter")]).is_ok_and(|v| truthy(&v));
    if !exists || pages(container).is_none() {
        return;
    }
    for (hook, callback, priority, accepted) in [
        (
            "wp_privacy_personal_data_exporters",
            DEFAULT_EXPORTERS_FILTER,
            1,
            1,
        ),
        (
            "wp_privacy_personal_data_erasers",
            DEFAULT_ERASERS_FILTER,
            10,
            1,
        ),
        (
            "wp_privacy_personal_data_export_page",
            EXPORT_PAGE_FILTER,
            10,
            7,
        ),
        (
            "wp_privacy_personal_data_erasure_page",
            ERASURE_PAGE_FILTER,
            10,
            5,
        ),
    ] {
        let _ = call(
            "add_filter",
            &[s(hook), s(callback), Php::Int(priority), Php::Int(accepted)],
        );
    }
}

/// [`DEFAULT_EXPORTERS_FILTER`] and [`DEFAULT_ERASERS_FILTER`]: the port's registrations set on the array, by key,
/// in the port's order; anything but an array is passed on.
pub(crate) fn default_registrations(
    container: &Container,
    exporters: bool,
    args: &[Php],
) -> Result<Php, NativeError> {
    let given = args.first().cloned().unwrap_or(Php::Null);
    let Some(pages) = pages(container) else {
        return Ok(given);
    };
    let Php::Array(mut items) = given.read().into_owned() else {
        return Ok(given);
    };
    let defaults = if exporters {
        pages.default_exporters()
    } else {
        pages.default_erasers()
    };
    if let serde_json::Value::Object(entries) = defaults {
        for (key, entry) in entries {
            set(&mut items, key_of_str(&key), to_php(&from_json(&entry)));
        }
    }
    Ok(Php::Array(items))
}

/// [`EXPORT_PAGE_FILTER`]: `( $response, $exporter_index, $email_address, $page, $request_id, $send_as_email,
/// $exporter_key )`.
pub(crate) fn export_page_filter(container: &Container, args: &[Php]) -> Result<Php, NativeError> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Php::Null);
    let Some(pages) = pages(container) else {
        return Ok(arg(0));
    };
    step_answer(pages.export_page(
        to_json(&from_php(&arg(0))),
        php_int(&arg(1)),
        &text_of(&arg(2)),
        php_int(&arg(3)),
        RequestId(u64::try_from(php_int(&arg(4))).unwrap_or(0)),
        truthy(&arg(5)),
        &text_of(&arg(6)),
    ))
}

/// [`ERASURE_PAGE_FILTER`]: `( $response, $eraser_index, $email_address, $page, $request_id )`.
pub(crate) fn erasure_page_filter(container: &Container, args: &[Php]) -> Result<Php, NativeError> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(Php::Null);
    let Some(pages) = pages(container) else {
        return Ok(arg(0));
    };
    step_answer(pages.erasure_page(
        to_json(&from_php(&arg(0))),
        php_int(&arg(1)),
        &text_of(&arg(2)),
        php_int(&arg(3)),
        RequestId(u64::try_from(php_int(&arg(4))).unwrap_or(0)),
    ))
}

/// The page answer; a step the port ended ends the request with `wp_send_json_error( $data )`, as core's filter
/// does; a port's failure throws (logged; the route answers `privacy_write_failed`).
fn step_answer(
    answer: Result<Result<serde_json::Value, StepEnded>, PortError>,
) -> Result<Php, NativeError> {
    match answer {
        Ok(Ok(page)) => Ok(to_php(&from_json(&page))),
        Ok(Err(ended)) => {
            call("wp_send_json_error", &[to_php(&from_json(&ended.data))])?;
            Ok(Php::Null)
        }
        Err(PortError(detail)) => {
            crate::wp::error_log(&format!(
                "speedyspec admin privacy: a personal data step failed: {detail}"
            ));
            Err(NativeError::throw(
                "RuntimeException",
                "The personal data step failed.",
            ))
        }
    }
}

/// A JSON value as a neutral value (an integer number as an integer).
fn from_json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Int(i),
            None => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(text) => Value::String(text.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(from_json).collect()),
        serde_json::Value::Object(entries) => {
            Value::map(entries.iter().map(|(k, v)| (k.as_str(), from_json(v))))
        }
    }
}

/// A neutral value as a JSON value (bytes that are not UTF-8 as lossy text, a time as its text).
fn to_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => serde_json::Value::Bool(*b),
        Value::Int(i) => serde_json::Value::from(*i),
        Value::Float(f) => {
            serde_json::Number::from_f64(*f).map_or(serde_json::Value::Null, Into::into)
        }
        Value::String(text) => serde_json::Value::String(text.clone()),
        Value::Binary(bytes) => {
            serde_json::Value::String(String::from_utf8_lossy(bytes).into_owned())
        }
        Value::DateTime(time) => serde_json::Value::String(time.to_string()),
        Value::List(items) => serde_json::Value::Array(items.iter().map(to_json).collect()),
        Value::Map(entries) => serde_json::Value::Object(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), to_json(v)))
                .collect(),
        ),
    }
}
