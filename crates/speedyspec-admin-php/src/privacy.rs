//! The privacy routes' ports over PHP: [`AdminArea::privacy_ports`] builds `PrivacyPorts` from the container (every
//! area resolved with `optional_port`, `None` where nothing is bound), with the PHP adapter of the privacy routes'
//! own helpers ([`PhpPrivacyHelpers`]). The answer's list stays unbound until the People pages exist.
//!
//! Core's step filters, natively: while `PersonalDataPages` is bound, each request registers core's exporters and
//! erasers on the registration filters as default-filters.php does, at its priorities and in its order
//! ([`request_start`]). Core's two page steps are attached to the page filters at priority 10 only while a step fires
//! them ([`PhpPrivacyHelpers::filter_step`]), as admin-filters.php attaches `wp_privacy_process_personal_data_*_page()`
//! when the step loads `admin.php`, after the plugins: so a plugin's page filter at 10 runs before core's. A step the
//! port ends (`StepEnded`) ends the request as the PHP filter does, with `wp_send_json_error()`; a port's failure
//! throws.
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
use crate::people_form::{run, run_intercepting};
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
        posts: Option<Rc<dyn Posts>>,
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
unset( $GLOBALS['_ss_admin_privacy_registered'], $GLOBALS['_ss_admin_privacy_registered_hook'] );
$registered = apply_filters( $in[0], array() );
if ( ! is_array( $registered ) ) {
	return null;
}
$GLOBALS['_ss_admin_privacy_registered'] = array_values( $registered );
$GLOBALS['_ss_admin_privacy_registered_hook'] = $in[0];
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
$hook       = $GLOBALS['_ss_admin_privacy_registered_hook'] ?? '';
unset( $GLOBALS['_ss_admin_privacy_registered'], $GLOBALS['_ss_admin_privacy_registered_hook'] );
$response = call_user_func( $registered[ $in[0] ]['callback'], $in[1], $in[2] );
if ( is_wp_error( $response ) ) {
	return array( false, implode( ' ', $response->get_error_messages() ) );
}
return array( true, $response, $hook );";

/// `apply_filters( $hook, ...$args )`, the answer as [`answer`] reads it. Core's page step (`$in[2]`, taking `$in[3]`
/// arguments) is added at 10 just before the call, so it runs after every plugin filter at 10 (admin-filters.php
/// adds it late, after plugins load), and is removed afterwards, whatever happens.
const FILTER_STEP: &str =
    "$in = $GLOBALS['_ss_admin_form_hook']; unset( $GLOBALS['_ss_admin_form_hook'] );
if ( null !== $in[2] ) {
	add_filter( $in[0], $in[2], 10, $in[3] );
}
try {
	$response = apply_filters( $in[0], ...$in[1] );
} finally {
	if ( null !== $in[2] ) {
		remove_filter( $in[0], $in[2], 10 );
	}
}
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

/// The registrations hook whose entries [`CALL_REGISTERED`] calls, and the response key its step checks with
/// `is_array()` (privacy-actions.php:463 `data` for exporters, :671 `messages` for erasers).
const CHECKED_KEYS: [(&str, &str); 2] = [
    ("wp_privacy_personal_data_exporters", "data"),
    ("wp_privacy_personal_data_erasers", "messages"),
];

/// A value as the step's `is_array()` checks read it: [`from_php`] writes an object as `json_encode()` does (a map),
/// which those checks would pass, so an object answers `null`; anything else is converted as usual.
fn checked(value: &Php) -> Value {
    match &*value.read() {
        Php::Opaque(_) => Value::Null,
        _ => from_php(value),
    }
}

/// What an exporter or eraser returned, for the checks its step makes on it: `is_array( $response )`, then the one
/// key that step checks (see [`CHECKED_KEYS`]). A response that is an object answers `null`, and an object under
/// that key answers `null` there; every other value, other keys' objects included, is converted as usual and reaches
/// the page filter as the reference passes it on.
fn registered_answer(out: &Php) -> PhpAnswer {
    if !truthy(&item(out, 0)) {
        return PhpAnswer::WpError(text_of(&item(out, 1)));
    }
    let response = item(out, 1);
    let hook = text_of(&item(out, 2));
    let mut value = checked(&response);
    let key = CHECKED_KEYS
        .iter()
        .find(|(registrations, _)| *registrations == hook)
        .map(|(_, key)| *key);
    if let (Some(key), Value::Map(map)) = (key, &mut value) {
        let inner = match &*response.read() {
            Php::Array(items) => get(items, &key_of_str(key)).cloned(),
            _ => None,
        };
        if let Some(inner) = inner
            && matches!(&*inner.read(), Php::Opaque(_))
        {
            map.insert(key.to_owned(), Value::Null);
        }
    }
    PhpAnswer::Value(value)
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
        Ok(registered_answer(&run_intercepting(
            "privacy-callback",
            input,
            CALL_REGISTERED,
            true,
        )?))
    }

    fn filter_step(&self, hook: &str, args: &[Value]) -> Result<PhpAnswer, ShellFailure> {
        let (core, accepted) = match hook {
            EXPORT_PAGE_HOOK => (s(EXPORT_PAGE_FILTER), Php::Int(7)),
            ERASURE_PAGE_HOOK => (s(ERASURE_PAGE_FILTER), Php::Int(5)),
            _ => (Php::Null, Php::Null),
        };
        let input = crate::php_array::list(vec![
            s(hook),
            crate::php_array::list(args.iter().map(to_php).collect()),
            core,
            accepted,
        ]);
        let out = run_intercepting("privacy-step-filter", input, FILTER_STEP, true)?;
        // `wp_admin_privacy_rest_erase_page()`: `is_array( $response ) ? $response : array()`. An object would
        // convert to a map of its properties, so it answers `null`, which the step reads as no array. The export
        // page's object answer is left as it was (the reference fatals there).
        if hook == ERASURE_PAGE_HOOK && truthy(&item(&out, 0)) {
            return Ok(PhpAnswer::Value(checked(&item(&out, 1))));
        }
        Ok(answer(&out))
    }
}

// ---- Core's step filters, natively --------------------------------------------------------------------------------

/// `wp_privacy_process_personal_data_export_page()`, over `PersonalDataPages`.
pub(crate) const EXPORT_PAGE_FILTER: &str = "_ss_admin_privacy_export_page";
/// `wp_privacy_process_personal_data_erasure_page()`, over `PersonalDataPages`.
pub(crate) const ERASURE_PAGE_FILTER: &str = "_ss_admin_privacy_erasure_page";
/// Core's exporters registered at priority 1 (the user exporter), over `PersonalDataPages`.
pub(crate) const FIRST_EXPORTERS_FILTER: &str = "_ss_admin_privacy_default_first_exporters";
/// Core's other exporters (`wp_register_*_personal_data_exporter()`, at 10), over `PersonalDataPages`.
pub(crate) const DEFAULT_EXPORTERS_FILTER: &str = "_ss_admin_privacy_default_exporters";
/// Core's erasers (`wp_register_comment_personal_data_eraser()`, at 10), over `PersonalDataPages`.
pub(crate) const DEFAULT_ERASERS_FILTER: &str = "_ss_admin_privacy_default_erasers";

/// The page filters core's steps go on.
const EXPORT_PAGE_HOOK: &str = "wp_privacy_personal_data_export_page";
const ERASURE_PAGE_HOOK: &str = "wp_privacy_personal_data_erasure_page";

/// default-filters.php's exporters (L462–L464 at the pin): each key with its priority, in the order they are added
/// (comments and media at 10, then the user exporter at 1, which runs first).
const CORE_EXPORTERS: [(&str, i64); 3] = [
    ("wordpress-comments", 10),
    ("wordpress-media", 10),
    ("wordpress-user", 1),
];
/// default-filters.php's erasers (L465): the comments eraser at 10.
const CORE_ERASERS: [(&str, i64); 1] = [("wordpress-comments", 10)];

/// The registration array the steps keep between `registrations()` and `call_registered()`.
const REGISTERED_GLOBAL: &str = "_ss_admin_privacy_registered";

/// The bound `PersonalDataPages`, if any.
fn pages(container: &Container) -> Option<Rc<dyn PersonalDataPages>> {
    use speedyspec_wp_privacy_contracts::PERSONAL_DATA_PAGES;
    speedyspec_admin::optional_port::<dyn PersonalDataPages>(container, PERSONAL_DATA_PAGES)
        .ok()
        .flatten()
}

/// Forgets the registration array a step kept (its plugin callables), on every way out of a step and as each request
/// starts.
pub(crate) fn forget_registered() {
    if crate::exit_answer::exiting() {
        return;
    }
    let _ = speedyspec_php::eval(
        "speedyspec://admin/privacy-forget",
        &format!("unset( $GLOBALS['{REGISTERED_GLOBAL}'], $GLOBALS['{REGISTERED_GLOBAL}_hook'] );"),
    );
}

/// The request started: nothing a step kept is left; with `PersonalDataPages` bound, core's exporters and erasers on
/// the registration filters at default-filters.php's priorities (the user exporter at 1, the others at 10).
pub(crate) fn request_start(container: &Container) {
    let exists = call("function_exists", &[s("add_filter")]).is_ok_and(|v| truthy(&v));
    if !exists {
        return;
    }
    forget_registered();
    if pages(container).is_none() {
        return;
    }
    for (hook, callback, priority) in [
        (
            "wp_privacy_personal_data_exporters",
            FIRST_EXPORTERS_FILTER,
            1,
        ),
        (
            "wp_privacy_personal_data_exporters",
            DEFAULT_EXPORTERS_FILTER,
            10,
        ),
        (
            "wp_privacy_personal_data_erasers",
            DEFAULT_ERASERS_FILTER,
            10,
        ),
    ] {
        let _ = call(
            "add_filter",
            &[s(hook), s(callback), Php::Int(priority), Php::Int(1)],
        );
    }
}

/// Which of core's registrations a registration filter adds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Defaults {
    /// The exporters default-filters.php adds at 1.
    FirstExporters,
    /// The exporters it adds at 10, then any other the port gives.
    Exporters,
    /// The erasers it adds at 10, then any other the port gives.
    Erasers,
}

/// The port's registrations `defaults` adds, in default-filters.php's order (the port's JSON object has no order of
/// its own): core's known keys of that priority first, then, at 10, any other key the port gives.
fn ordered(
    defaults: Defaults,
    entries: &serde_json::Map<String, serde_json::Value>,
) -> Vec<(String, serde_json::Value)> {
    let (core, priority): (&[(&str, i64)], i64) = match defaults {
        Defaults::FirstExporters => (&CORE_EXPORTERS, 1),
        Defaults::Exporters => (&CORE_EXPORTERS, 10),
        Defaults::Erasers => (&CORE_ERASERS, 10),
    };
    // Registration order within one priority is the order of the calls; across priorities, the lower runs first.
    let mut out: Vec<(String, serde_json::Value)> = core
        .iter()
        .filter(|(_, p)| *p == priority)
        .filter_map(|(key, _)| entries.get(*key).map(|v| ((*key).to_owned(), v.clone())))
        .collect();
    if priority == 10 {
        out.extend(
            entries
                .iter()
                .filter(|(key, _)| !core.iter().any(|(k, _)| k == key))
                .map(|(k, v)| (k.clone(), v.clone())),
        );
    }
    out
}

/// [`FIRST_EXPORTERS_FILTER`], [`DEFAULT_EXPORTERS_FILTER`] and [`DEFAULT_ERASERS_FILTER`]: the port's registrations
/// `defaults` names, set on the array by key in default-filters.php's order; anything but an array is passed on.
pub(crate) fn default_registrations(
    container: &Container,
    defaults: Defaults,
    args: &[Php],
) -> Result<Php, NativeError> {
    let given = args.first().cloned().unwrap_or(Php::Null);
    let Some(pages) = pages(container) else {
        return Ok(given);
    };
    let Php::Array(mut items) = given.read().into_owned() else {
        return Ok(given);
    };
    let registered = match defaults {
        Defaults::Erasers => pages.default_erasers(),
        _ => pages.default_exporters(),
    };
    if let serde_json::Value::Object(entries) = registered {
        for (key, entry) in ordered(defaults, &entries) {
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
