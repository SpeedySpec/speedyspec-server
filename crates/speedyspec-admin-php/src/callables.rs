//! PHP callables behind the admin contracts' ports: a plugin page's `data_callback`, `capability_callback`,
//! `screen_setup` and `screen_scripts`.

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
use crate::wp::{doing_it_wrong, php_bytes, php_int, php_string, text_of, translate, truthy};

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
/// when it threw (the failure is logged under `WP_DEBUG`, never shown) or died.
///
/// `_wp_admin_throw_on_die()` is the reference's `screen-capture.php`, which a prepared WordPress release loads but a
/// SpeedySpec worker without one does not, so it is called when defined rather than assumed.
fn capture_value(callback: &Callable, args: &[Value], label: &[u8]) -> Option<Value> {
    let restore_die = php(
        "function_exists",
        &[Value::Str("_wp_admin_throw_on_die".into())],
    )
    .filter(truthy)
    .and_then(|_| php("_wp_admin_throw_on_die", &[]));
    // Only buffers this call opened are cleaned; when the level is unknown nothing is buffered and nothing cleaned, so
    // the caller's buffers are never touched.
    let level = php("ob_get_level", &[]).map(|v| php_int(&v));
    if level.is_some() {
        let _ = php("ob_start", &[]);
    }
    let result = callback.call(args);
    if let Some(level) = level {
        while php("ob_get_level", &[]).is_some_and(|v| php_int(&v) > level) {
            if php("ob_end_clean", &[]).is_none() {
                break;
            }
        }
    }
    if let Some(restore) = restore_die {
        let _ = speedyspec_php::call(&restore, &[]);
    }
    match result {
        Ok(value) => Some(value),
        Err(failure) => {
            if debugging() {
                let message = match &failure.exception {
                    Some(exception) => speedyspec_php::call(
                        &Value::Array(vec![
                            (Key::Int(0), exception.clone()),
                            (Key::Int(1), Value::Str("getMessage".into())),
                        ]),
                        &[],
                    )
                    .map(|m| php_bytes(&m))
                    .unwrap_or_default(),
                    None => failure.error.to_string().into_bytes(),
                };
                let mut line = label.to_vec();
                line.extend_from_slice(b" failed: ");
                line.extend_from_slice(&message);
                let _ = php("error_log", &[php_string(line)]);
            }
            None
        }
    }
}

/// `$name( ...$args )`, `None` when PHP could not call it.
fn php(name: &str, args: &[Value]) -> Option<Value> {
    speedyspec_php::call(&Value::Str(name.to_owned()), args).ok()
}

/// `defined( 'WP_DEBUG' ) && WP_DEBUG`.
fn debugging() -> bool {
    php("defined", &[Value::Str("WP_DEBUG".into())])
        .filter(truthy)
        .and_then(|_| php("constant", &[Value::Str("WP_DEBUG".into())]))
        .is_some_and(|v| truthy(&v))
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
    let empty = || AdminReply::ok(OperationValue::map(Vec::<(String, OperationValue)>::new()));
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

/// A page's `screen_setup` or `screen_scripts`, called inside the screen's scope as `_wp_admin_run_screen_hook()`
/// calls it: with the screen's ID and the query it is given.
pub(crate) struct PhpScreenCallback(pub(crate) Callable);

impl ScreenCallback for PhpScreenCallback {
    fn call(&self, screen_id: &str, query: &BTreeMap<String, String>) -> Result<(), AdminError> {
        let query = query
            .iter()
            .map(|(key, value)| (Key::Str(key.clone()), Value::Str(value.clone())))
            .collect();
        self.0
            .call(&[Value::Str(screen_id.to_owned()), Value::Array(query)])
            .map(|_| ())
            .map_err(|failure| AdminError::Handler {
                code: "ss_admin_screen_callback_failed".into(),
                message: failure.error.to_string(),
                status: 500,
            })
    }
}
