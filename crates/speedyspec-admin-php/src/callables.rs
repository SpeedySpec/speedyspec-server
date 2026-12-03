//! PHP callables behind the admin contracts' ports: a plugin page's `data_callback`, `capability_callback`,
//! `screen_setup`, `screen_scripts` and `screen_render`.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::safe_admin_path_bytes;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PageCapabilityFilter, PageDataSource, ScreenCallback,
};
use speedyspec_hooks::{Key, Value};
use speedyspec_operation_contracts::Value as OperationValue;
use speedyspec_php::Callable;
use speedyspec_rest_contracts::{RestRequest, SharedRequest};

use crate::convert::from_php;
use crate::wp::{doing_it_wrong, php_bytes, php_string, text_of, translate, truthy};

/// Builds the `WP_REST_Request` a data callback is given from the request the bridge builds; the runtime injects it
/// (the REST transport's PHP adapter owns the proxy class), so this crate does not depend on that adapter.
pub type RequestObject = Rc<dyn Fn(&SharedRequest) -> Value>;

/// The route a data callback's request is for: the router that answers admin pages.
const ROUTER_ROUTE: &str = "/ss-admin-api/v1/router";

/// A `data_callback`: called with a `WP_REST_Request` for the router call (route, params including `path` and
/// `context`, headers, body); its associative array is the page data, or a `WP_Admin_Page_Redirect` is a redirect.
pub(crate) struct PhpPageData {
    callback: Callable,
    request_object: RequestObject,
}

impl PhpPageData {
    pub(crate) fn new(callback: Callable, request_object: RequestObject) -> Self {
        PhpPageData {
            callback,
            request_object,
        }
    }
}

/// The REST request a call stands for: `PageDataSource::data` has no `SharedRequest`, so one is built from the call.
fn rest_request(call: &AdminCall) -> RestRequest {
    let params = |m: &BTreeMap<String, OperationValue>| -> IndexMap<String, OperationValue> {
        m.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    };
    let mut request = RestRequest::new(call.method, ROUTER_ROUTE);
    request.route = Some(ROUTER_ROUTE.to_owned());
    request.url_params = params(&call.path_params);
    request.query_params = params(&call.query);
    request.headers = call
        .headers
        .iter()
        .map(|(name, values)| (name.clone(), values.clone()))
        .collect();
    request.body = call.raw_body.clone();
    if let OperationValue::Map(body) = &call.body {
        request.json_params = body.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        request.json_body = true;
    }
    request
}

/// `(string) $request['path']`, as bytes: the query's `path` wins over the route's, as `WP_REST_Request` orders them.
fn path_bytes(call: &AdminCall) -> Vec<u8> {
    let found = call
        .query
        .get("path")
        .or_else(|| call.path_params.get("path"));
    match found {
        Some(OperationValue::String(s)) => s.as_bytes().to_vec(),
        Some(OperationValue::Binary(b)) => b.clone(),
        Some(OperationValue::Int(i)) => i.to_string().into_bytes(),
        _ => Vec::new(),
    }
}

/// `_wp_admin_capture_value()` for the data callback: the callback's return value, its output discarded; `None`
/// when it threw (the failure is logged under `WP_DEBUG`, never shown) or died (`wp_die()` throws while it runs, as
/// on a classic screen the detached admin enters).
fn capture_value(callback: &Callable, args: &[Value], label: &[u8]) -> Option<Value> {
    use crate::classic::capture::{exit_pending, log_failure, ob_level, unwind_to};
    // Unintercepted, a die would end the request, and an exit would print the callback's output as the answer: the
    // callback does not run.
    crate::exit_answer::ensure_handler().ok()?;
    let die = crate::classic::die::Interception::begin(false).ok()?;
    // Only buffers this call opened are cleaned; when the level is unknown nothing is buffered and nothing cleaned, so
    // the caller's buffers are never touched.
    let level = ob_level();
    if level.is_some() {
        let _ = php("ob_start", &[]);
    }
    let result = callback.call(args);
    if let (Some(level), Err(failure)) = (level, &result)
        && matches!(failure.error, speedyspec_php::PhpError::Exit(_))
        && exit_pending()
    {
        // The exit ends the script (under the admin API's native callback): the shared exit answer gives the answer
        // its caller set (the router's whole answer, with no data), else that of a failed data callback; what it
        // printed is discarded.
        // Taken now: the caller goes on (and unsets it) before the script ends; the shutdown function builds it.
        let answer = crate::exit_answer::data_answer();
        crate::exit_answer::latch(crate::exit_answer::Latched {
            level,
            hook: None,
            parts: Vec::new(),
            answer: Rc::new(move |_| answer()),
        });
    }
    if let Some(level) = level {
        unwind_to(level);
    }
    drop(die);
    result
        .inspect_err(|failure| log_failure(label, failure))
        .ok()
}

/// The data of a page whose callback failed: empty (`{}`).
fn failed_data_body() -> OperationValue {
    OperationValue::map(Vec::<(String, OperationValue)>::new())
}

/// `$name( ...$args )`, `None` when PHP could not call it.
fn php(name: &str, args: &[Value]) -> Option<Value> {
    speedyspec_php::call(&Value::Str(name.to_owned()), args).ok()
}

/// The safe path of a `WP_Admin_Page_Redirect` the callback returned, `None` for any other value (the object checks
/// its path itself; checked again, so that no unsafe path is ever sent).
fn redirect_path(value: &Value) -> Option<Vec<u8>> {
    if !matches!(&*value.read(), Value::Opaque(_)) {
        return None;
    }
    let is_redirect = php(
        "is_a",
        &[value.clone(), Value::Str("WP_Admin_Page_Redirect".into())],
    )?;
    if !truthy(&is_redirect) {
        return None;
    }
    let path = speedyspec_php::call(
        &Value::Array(vec![
            (Key::Int(0), value.clone()),
            (Key::Int(1), Value::Str("get_path".into())),
        ]),
        &[],
    )
    .ok()?;
    safe_admin_path_bytes(&php_bytes(&path))
}

/// The reply of a data callback's return value (`None`: it failed).
fn reply_for(returned: Option<Value>) -> AdminReply {
    let empty = || AdminReply::ok(failed_data_body());
    let Some(value) = returned else {
        return empty();
    };
    if let Some(path) = redirect_path(&value) {
        // 303: the page has no data, the admin site goes to `redirect`.
        return AdminReply {
            status: 303,
            body: OperationValue::map([
                ("redirect", from_php(&php_string(path))),
                ("location", OperationValue::Null),
            ]),
            headers: Vec::new(),
        };
    }
    let keyed = match &*value.read() {
        Value::Array(items) => {
            items.is_empty()
                || !items
                    .iter()
                    .enumerate()
                    .all(|(i, (k, _))| *k == Key::Int(i as i64))
        }
        _ => false,
    };
    if keyed {
        return AdminReply::ok(from_php(&value));
    }
    let _ = doing_it_wrong(
        "WP_REST_Admin_Router_Controller::get_item",
        &translate("The data callback of an admin page must return an associative array.")
            .unwrap_or_else(|_| {
                "The data callback of an admin page must return an associative array.".into()
            }),
        "7.3.0",
    );
    empty()
}

impl PageDataSource for PhpPageData {
    fn data(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let shared: SharedRequest = Rc::new(RefCell::new(rest_request(call)));
        let request = (self.request_object)(&shared);
        let mut label = b"The data callback of ".to_vec();
        label.extend_from_slice(&path_bytes(call));
        Ok(reply_for(capture_value(&self.callback, &[request], &label)))
    }
}

/// A `capability_callback`: given the page's capability, the one to check.
pub(crate) struct PhpCapabilityFilter(pub(crate) Callable);

impl PageCapabilityFilter for PhpCapabilityFilter {
    fn capability(&self, capability: &str) -> String {
        match self.0.call(&[Value::Str(capability.to_owned())]) {
            Ok(value) => text_of(&value),
            // A failing callback grants nothing: an empty capability is refused (fail closed).
            Err(_) => String::new(),
        }
    }
}

/// A page's `screen_setup`, `screen_scripts` or `screen_render`, called inside the screen's scope as `_wp_admin_run_screen_hook()`
/// calls it (`_wp_admin_capture_callback_as()`): with the screen's ID and the query it is given, what it prints
/// discarded; one that throws or calls `wp_die()` fails alone (logged under `WP_DEBUG`). One that exits ends the
/// request: the route's answer (or the classic environment's) is the response.
pub(crate) struct PhpScreenCallback {
    pub(crate) callback: Callable,
    /// `screen_setup`, `screen_scripts` or `screen_render`, for the log.
    pub(crate) hook: &'static str,
}

impl ScreenCallback for PhpScreenCallback {
    fn call(&self, screen_id: &str, query: &BTreeMap<String, String>) -> Result<(), AdminError> {
        use crate::classic::capture::{buffered, exit_pending, ob_level};
        use speedyspec_admin_contracts::Interrupted;

        let query = query
            .iter()
            .map(|(key, value)| (Key::Str(key.clone()), Value::Str(value.clone())))
            .collect();
        let args = [Value::Str(screen_id.to_owned()), Value::Array(query)];
        let label = format!("The {} of the admin page {screen_id}", self.hook);
        let failed = || AdminError::Handler {
            code: "ss_admin_screen_callback_failed".into(),
            message: format!("{label} failed."),
            status: 500,
        };
        // Unintercepted, an exit would print the callback's output as the answer: the callback does not run.
        crate::exit_answer::ensure_handler().map_err(|_| failed())?;
        let level = ob_level().unwrap_or(0);
        match buffered(label.as_bytes(), || self.callback.call(&args)) {
            Ok(_) => Ok(()),
            Err(why) => {
                if why == Interrupted::Exited && exit_pending() {
                    crate::exit_answer::note_exiting();
                    let answer = match crate::exit_answer::screen_answer() {
                        Some(route) => Rc::new(move |_: &[(String, String)]| route())
                            as crate::exit_answer::ExitAnswer,
                        None => crate::exit_answer::default_exit_answer(),
                    };
                    crate::exit_answer::latch(crate::exit_answer::Latched {
                        level,
                        hook: None,
                        parts: Vec::new(),
                        answer,
                    });
                }
                Err(failed())
            }
        }
    }
}
