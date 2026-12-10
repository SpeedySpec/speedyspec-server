//! The native area: `Rest::bind`, the proxies' native functions, and each request's start and end.

use std::rc::Rc;

use speedyspec_operation_contracts::Value;
use speedyspec_operation_php::convert::{from_php, to_php};
use speedyspec_php::NativeArea;
use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::{Key, Value as PhpValue};
use speedyspec_rest::REST;
use speedyspec_rest_contracts::{RestBinding, RestMethod, header_key};
use speedyspec_transport_contracts::BindingStore;

use crate::handles;

const FACADE: &str = include_str!("php/rest.php");
const TRUNK_SERVER: &str = include_str!("php/trunk-rest-server.php");
const SHIM_SERVER: &str = include_str!("php/wp-rest-server.php");
const PROXIES: &str = include_str!("php/proxies.php");
const NATIVE: &str = "SpeedySpec\\Rest\\Native\\";
const REGISTRATION_EXCEPTION: &str = "SpeedySpec\\Operation\\RegistrationException";

thread_local! {
    static LEGACY_HOOKED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SERVICE: std::cell::RefCell<Option<Rc<crate::RestService>>> = const { std::cell::RefCell::new(None) };
    static BINDINGS: std::cell::RefCell<Option<Rc<dyn BindingStore>>> = const { std::cell::RefCell::new(None) };
}

fn service() -> Result<Rc<crate::RestService>, NativeError> {
    SERVICE.with(|s| s.borrow().clone()).ok_or_else(|| {
        NativeError::throw(REGISTRATION_EXCEPTION, "the REST service is not available")
    })
}

/// The current site's REST server, as `rest_do_request()` reaches it, for in-process callers that stand for a REST
/// request (the admin journal sends each replayed route through its `dispatch_batched` pipeline). An error while no
/// [`RestArea`] has a service, or when the server cannot be built.
pub fn rest_server()
-> Result<Rc<speedyspec_rest::RestServer>, speedyspec_operation_contracts::OperationError> {
    let service = SERVICE.with(|s| s.borrow().clone()).ok_or_else(|| {
        speedyspec_operation_contracts::OperationError::new(
            "rest_unavailable",
            speedyspec_operation_contracts::Category::Unavailable,
            "the REST service is not available",
        )
    })?;
    service.server()
}

/// Hooks `rest_api_init` into `wp_operations_init` (through WordPress's `rest_get_server()`), once per request, so
/// legacy routes register while the operation registries are open.
pub(crate) fn ensure_legacy_hook() {
    if LEGACY_HOOKED.with(std::cell::Cell::get) {
        return;
    }
    let exists = speedyspec_php::call(
        &PhpValue::Str("function_exists".into()),
        &[PhpValue::Str("add_action".into())],
    );
    if !matches!(exists, Ok(PhpValue::Bool(true))) {
        return;
    }
    let hooked = speedyspec_php::call(
        &PhpValue::Str("add_action".into()),
        &[
            PhpValue::Str("wp_operations_init".into()),
            PhpValue::Str("SpeedySpec\\Rest\\Internal\\Adapter::rest_init".into()),
        ],
    );
    if hooked.is_ok() {
        LEGACY_HOOKED.with(|h| h.set(true));
    }
}

fn native_legacy_register(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let service = service()?;
    let namespace = arg_text(args, 0);
    let route = arg_text(args, 1);
    let handlers = args.get(2).cloned().unwrap_or(PhpValue::Null);
    let replace = matches!(args.get(3), Some(PhpValue::Bool(true)));
    for problem in crate::legacy::register(&service, &namespace, &route, &handlers, replace) {
        eprintln!("speedyspec_wordpress: a legacy REST route was not registered: {problem}");
    }
    Ok(PhpValue::Null)
}

fn php_field<'a>(items: &'a [(Key, PhpValue)], name: &str) -> Option<&'a PhpValue> {
    items
        .iter()
        .find(|(k, _)| *k == Key::Str(name.into()))
        .map(|(_, v)| v)
}

fn php_map(value: Option<&PhpValue>) -> indexmap::IndexMap<String, Value> {
    match value.map(from_php) {
        Some(Ok(Value::Map(map))) => map,
        _ => indexmap::IndexMap::new(),
    }
}

/// `WP_REST_Server::dispatch()`: any `WP_REST_Request`, through the Rust REST server, as a `WP_REST_Response`.
/// A new `WP_REST_Server` starts with no legacy routes.
fn native_legacy_reset(_args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    crate::legacy::reset();
    Ok(PhpValue::Null)
}

fn native_dispatch(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let service = service()?;
    let request = args.first().cloned().unwrap_or(PhpValue::Null);
    let Some(PhpValue::Array(parts)) = crate::errors::adapter("read_request", &[request]) else {
        return Err(NativeError::throw(
            "InvalidArgumentException",
            "dispatch takes a WP_REST_Request",
        ));
    };
    let method_name = match php_field(&parts, "method") {
        Some(PhpValue::Str(m)) => m.clone(),
        _ => "GET".into(),
    };
    // A method REST does not serve (an empty one included) matches no route: WordPress answers rest_no_route.
    let known = RestMethod::parse(&method_name);
    let (method, head) = match known {
        Some(RestMethod::Head) => (RestMethod::Head, true),
        Some(method) => (method, false),
        None => (RestMethod::Get, false),
    };
    let route = match php_field(&parts, "route") {
        Some(PhpValue::Str(r)) => r.clone(),
        _ => String::new(),
    };
    let mut rest = speedyspec_rest_contracts::RestRequest::new(method, &route);
    rest.head = head;
    rest.url_params = php_map(php_field(&parts, "url"));
    rest.query_params = php_map(php_field(&parts, "query"));
    rest.body_params = php_map(php_field(&parts, "body"));
    rest.json_params = php_map(php_field(&parts, "json"));
    rest.json_body = matches!(php_field(&parts, "json_body"), Some(PhpValue::Bool(true)));
    rest.default_params = php_map(php_field(&parts, "defaults"));
    if let Some(PhpValue::Array(headers)) = php_field(&parts, "headers") {
        for (key, values) in headers {
            let Key::Str(name) = key else { continue };
            let list = match values {
                PhpValue::Array(items) => items
                    .iter()
                    .filter_map(|(_, v)| match v {
                        PhpValue::Str(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                PhpValue::Str(s) => vec![s.clone()],
                _ => continue,
            };
            rest.headers.insert(header_key(name), list);
        }
    }
    if let Some(PhpValue::Str(raw)) = php_field(&parts, "raw") {
        rest.body = raw.clone().into_bytes();
    }
    let shared = Rc::new(std::cell::RefCell::new(rest));
    let response = match (known, service.server()) {
        (None, _) => speedyspec_rest::errors::error_response(
            &speedyspec_operation_contracts::OperationError::new(
                "operation_not_found",
                speedyspec_operation_contracts::Category::NotFound,
                "no route",
            ),
        ),
        (Some(_), Ok(server)) => server.dispatch_raw(shared.clone(), &service.caller()),
        (Some(_), Err(error)) => speedyspec_rest::errors::error_response(&error),
    };
    let (matched, operation) = {
        let r = shared.borrow();
        (r.route.clone(), r.operation.clone())
    };
    let handler = operation
        .as_deref()
        .and_then(crate::legacy::handler)
        .unwrap_or(PhpValue::Null);
    let links = PhpValue::Array(
        response
            .links
            .iter()
            .enumerate()
            .map(|(i, l)| {
                (
                    Key::Int(i as i64),
                    PhpValue::Array(vec![
                        (Key::Str("rel".into()), PhpValue::Str(l.rel.clone())),
                        (Key::Str("href".into()), PhpValue::Str(l.href.clone())),
                        (Key::Str("embeddable".into()), PhpValue::Bool(l.embeddable)),
                    ]),
                )
            })
            .collect(),
    );
    let headers = PhpValue::Array(
        response
            .headers
            .iter()
            .map(|(k, v)| (Key::Str(k.clone()), PhpValue::Str(v.clone())))
            .collect(),
    );
    let made = crate::errors::adapter(
        "response_from",
        &[PhpValue::Array(vec![
            (Key::Str("data".into()), response_data(&response.data)),
            (
                Key::Str("status".into()),
                PhpValue::Int(i64::from(response.status)),
            ),
            (Key::Str("headers".into()), headers),
            (Key::Str("links".into()), links),
            (
                Key::Str("route".into()),
                matched.map_or(PhpValue::Null, PhpValue::Str),
            ),
            (Key::Str("handler".into()), handler),
        ])],
    );
    let made = made.ok_or_else(|| {
        NativeError::throw("RuntimeException", "the REST response could not be built")
    })?;
    // As WordPress's dispatch changes the caller's request (URL parameters, defaults, sanitized values), hand them back.
    let r = shared.borrow();
    Ok(PhpValue::Array(vec![
        (Key::Str("response".into()), made),
        (
            Key::Str("request".into()),
            PhpValue::Array(vec![
                (Key::Str("url".into()), map_value(&r.url_params)),
                (Key::Str("query".into()), map_value(&r.query_params)),
                (Key::Str("body".into()), map_value(&r.body_params)),
                (Key::Str("defaults".into()), map_value(&r.default_params)),
            ]),
        ),
    ]))
}

/// The new-style operations' routes, for `WP_REST_Server::get_routes()`.
fn native_routes(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let service = service()?;
    let namespace = arg_text(args, 0);
    let Ok(server) = service.server() else {
        return Ok(PhpValue::Array(vec![]));
    };
    let registries = server.registries().clone();
    let list = server
        .table()
        .routes()
        .into_iter()
        .filter(|e| {
            !e.operation.starts_with("legacy-rest/")
                && (namespace.is_empty() || e.namespace == namespace)
        })
        .enumerate()
        .map(|(i, entry)| {
            let args = speedyspec_operation_contracts::OperationCatalog::get_operation(
                registries.as_ref(),
                &entry.operation,
            )
            .map(|spec| match &spec.input.schema.kind {
                speedyspec_operation_contracts::SchemaKind::Object { properties, .. } => {
                    PhpValue::Array(
                        properties
                            .iter()
                            .map(|(name, p)| {
                                let mut arg =
                                    vec![(Key::Str("required".into()), PhpValue::Bool(p.required))];
                                if let Some(t) = schema_type(&p.schema.kind) {
                                    arg.insert(
                                        0,
                                        (Key::Str("type".into()), PhpValue::Str(t.into())),
                                    );
                                }
                                (Key::Str(name.clone()), PhpValue::Array(arg))
                            })
                            .collect(),
                    )
                }
                _ => PhpValue::Array(vec![]),
            })
            .unwrap_or(PhpValue::Array(vec![]));
            let methods = PhpValue::Array(
                entry
                    .methods
                    .iter()
                    .enumerate()
                    .map(|(j, m)| (Key::Int(j as i64), PhpValue::Str(m.as_str().into())))
                    .collect(),
            );
            (
                Key::Int(i as i64),
                PhpValue::Array(vec![
                    (Key::Str("route".into()), PhpValue::Str(entry.route.clone())),
                    (
                        Key::Str("namespace".into()),
                        PhpValue::Str(entry.namespace.clone()),
                    ),
                    (Key::Str("methods".into()), methods),
                    (Key::Str("args".into()), args),
                ]),
            )
        })
        .collect();
    Ok(PhpValue::Array(list))
}

fn schema_type(kind: &speedyspec_operation_contracts::SchemaKind) -> Option<&'static str> {
    use speedyspec_operation_contracts::SchemaKind;
    Some(match kind {
        SchemaKind::Boolean => "boolean",
        SchemaKind::Integer { .. } => "integer",
        SchemaKind::Number { .. } => "number",
        SchemaKind::String { .. } | SchemaKind::DateTime | SchemaKind::Binary { .. } => "string",
        SchemaKind::Array { .. } => "array",
        SchemaKind::Object { .. } | SchemaKind::Ref { .. } => "object",
        SchemaKind::Any | SchemaKind::OneOf { .. } => return None,
    })
}

/// The new-style operations' namespaces, for `WP_REST_Server::get_namespaces()`.
fn native_namespaces(_args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let service = service()?;
    let Ok(server) = service.server() else {
        return Ok(PhpValue::Array(vec![]));
    };
    let mut seen: Vec<String> = Vec::new();
    for entry in server.table().routes() {
        if !entry.operation.starts_with("legacy-rest/") && !seen.contains(&entry.namespace) {
            seen.push(entry.namespace);
        }
    }
    Ok(PhpValue::Array(
        seen.into_iter()
            .enumerate()
            .map(|(i, n)| (Key::Int(i as i64), PhpValue::Str(n)))
            .collect(),
    ))
}

/// Declares the proxy classes in this request, once WordPress's `WP_REST_Request` exists to extend.
pub(crate) fn ensure_proxies() {
    let exists = |class: &str| {
        matches!(
            speedyspec_php::call(
                &PhpValue::Str("class_exists".into()),
                &[PhpValue::Str(class.into())]
            ),
            Ok(PhpValue::Bool(true))
        )
    };
    if exists("SpeedySpec\\Rest\\RequestProxy") || !exists("WP_REST_Request") {
        return;
    }
    if let Err(err) = speedyspec_php::eval("speedyspec://rest/proxies", PROXIES) {
        eprintln!("speedyspec_wordpress: declaring the REST proxies failed: {err}");
    }
}

fn stale() -> NativeError {
    NativeError::throw(
        "LogicException",
        "the REST request or response this object stood for has ended",
    )
}

fn handle_of(args: &[PhpValue]) -> Result<u64, NativeError> {
    match args.first() {
        Some(PhpValue::Int(h)) if *h > 0 => Ok(*h as u64),
        _ => Err(stale()),
    }
}

fn arg_text(args: &[PhpValue], i: usize) -> String {
    match args.get(i) {
        Some(PhpValue::Str(s)) => s.clone(),
        Some(PhpValue::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn plain(value: Option<&PhpValue>) -> Result<Value, NativeError> {
    from_php(value.unwrap_or(&PhpValue::Null))
        .map_err(|e| NativeError::throw("InvalidArgumentException", e.message))
}

fn map_value(map: &indexmap::IndexMap<String, Value>) -> PhpValue {
    to_php(&Value::Map(map.clone()))
}

fn native_request_get(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let request = handles::request(handle_of(args)?).ok_or_else(stale)?;
    let r = request.borrow();
    Ok(match arg_text(args, 1).as_str() {
        "method" => PhpValue::Str(if r.head {
            "HEAD".into()
        } else {
            r.method.as_str().into()
        }),
        "route" => PhpValue::Str(r.path.clone()),
        "param" => r
            .params()
            .get(&arg_text(args, 2))
            .map_or(PhpValue::Null, to_php),
        "has_param" => PhpValue::Bool(r.params().contains_key(&arg_text(args, 2))),
        "params" => map_value(&r.params()),
        "url_params" => map_value(&r.url_params),
        "query_params" => map_value(&r.query_params),
        "body_params" => map_value(&r.body_params),
        "json_params" => map_value(&r.json_params),
        "header_list" => {
            r.headers
                .get(&header_key(&arg_text(args, 2)))
                .map_or(PhpValue::Null, |values| {
                    PhpValue::Array(
                        values
                            .iter()
                            .enumerate()
                            .map(|(i, v)| (Key::Int(i as i64), PhpValue::Str(v.clone())))
                            .collect(),
                    )
                })
        }
        "header" => r
            .headers
            .get(&header_key(&arg_text(args, 2)))
            .map_or(PhpValue::Null, |values| PhpValue::Str(values.join(","))),
        "headers" => PhpValue::Array(
            r.headers
                .iter()
                .map(|(k, values)| {
                    let list = values
                        .iter()
                        .enumerate()
                        .map(|(i, v)| (Key::Int(i as i64), PhpValue::Str(v.clone())))
                        .collect();
                    (Key::Str(k.clone()), PhpValue::Array(list))
                })
                .collect(),
        ),
        "default_params" => map_value(&r.default_params),
        "attributes" => r
            .operation
            .as_deref()
            .and_then(crate::legacy::handler)
            .unwrap_or(PhpValue::Array(vec![])),
        "body" => match String::from_utf8(r.body.clone()) {
            Ok(text) => PhpValue::Str(text),
            Err(e) => PhpValue::Bytes(e.into_bytes()),
        },
        other => {
            return Err(NativeError::throw(
                "LogicException",
                format!("unknown request field {other}"),
            ));
        }
    })
}

fn native_request_set(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let request = handles::request(handle_of(args)?).ok_or_else(stale)?;
    let mut guard = request.borrow_mut();
    let r = &mut *guard;
    match arg_text(args, 1).as_str() {
        "method" => {
            if let Some(method) = RestMethod::parse(&arg_text(args, 2)) {
                r.method = method;
            }
        }
        "route" => r.path = arg_text(args, 2),
        "param" => {
            let value = plain(args.get(3))?;
            r.set_param(&arg_text(args, 2), value);
        }
        "unset" => {
            let key = arg_text(args, 2);
            for map in [
                &mut r.url_params,
                &mut r.query_params,
                &mut r.body_params,
                &mut r.json_params,
            ] {
                map.shift_remove(&key);
            }
        }
        "add_header" => {
            let value = arg_text(args, 3);
            r.headers
                .entry(header_key(&arg_text(args, 2)))
                .or_default()
                .push(value);
        }
        "remove_header" => {
            r.headers.shift_remove(&header_key(&arg_text(args, 2)));
        }
        "headers" => {
            if !matches!(args.get(3), Some(PhpValue::Bool(false))) {
                r.headers.clear();
            }
            if let Value::Map(map) = plain(args.get(2))? {
                for (k, v) in map {
                    let values = match v {
                        Value::List(items) => items
                            .iter()
                            .filter_map(|i| match i {
                                Value::String(s) => Some(s.clone()),
                                _ => None,
                            })
                            .collect(),
                        Value::String(s) => vec![s],
                        _ => continue,
                    };
                    r.headers.insert(header_key(&k), values);
                }
            }
        }
        "url_params" | "query_params" | "body_params" | "default_params" => {
            let map = match plain(args.get(2))? {
                Value::Map(map) => map,
                _ => indexmap::IndexMap::new(),
            };
            match arg_text(args, 1).as_str() {
                "url_params" => r.url_params = map,
                "query_params" => r.query_params = map,
                "default_params" => r.default_params = map,
                _ => r.body_params = map,
            }
        }
        "body" => r.body = arg_text(args, 2).into_bytes(),
        "header" => {
            let values = match args.get(3) {
                Some(PhpValue::Array(items)) => items
                    .iter()
                    .filter_map(|(_, v)| match v {
                        PhpValue::Str(s) => Some(s.clone()),
                        _ => None,
                    })
                    .collect(),
                _ => vec![arg_text(args, 3)],
            };
            r.headers.insert(header_key(&arg_text(args, 2)), values);
        }
        other => {
            return Err(NativeError::throw(
                "LogicException",
                format!("unknown request field {other}"),
            ));
        }
    }
    Ok(PhpValue::Null)
}

/// A response's data as PHP: [`data_to_php`] with PHP's empty object (`new stdClass()`), an empty array where the
/// adapter cannot make one.
fn response_data(data: &Value) -> PhpValue {
    data_to_php(data, &|| {
        crate::errors::adapter("empty_object", &[]).unwrap_or(PhpValue::Array(Vec::new()))
    })
}

/// `data` as PHP for a `WP_REST_Response`, as [`to_php`] gives it but with each empty map made by `object`: a neutral
/// map is an object (an empty PHP array comes back a list, so an empty map is one Rust built), and the PHP transport
/// then encodes it `{}` as the native encoder does, not `[]`.
fn data_to_php(data: &Value, object: &dyn Fn() -> PhpValue) -> PhpValue {
    match data {
        Value::Map(map) if map.is_empty() => object(),
        Value::Map(map) => PhpValue::Array(
            map.iter()
                .map(|(k, v)| (Key::Str(k.clone()), data_to_php(v, object)))
                .collect(),
        ),
        Value::List(items) => PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), data_to_php(v, object)))
                .collect(),
        ),
        other => to_php(other),
    }
}

fn native_response_get(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let response = handles::response(handle_of(args)?).ok_or_else(stale)?;
    let r = response.borrow();
    Ok(match arg_text(args, 1).as_str() {
        "data" => response_data(&r.data),
        "status" => PhpValue::Int(i64::from(r.status)),
        "headers" => PhpValue::Array(
            r.headers
                .iter()
                .map(|(k, v)| (Key::Str(k.clone()), PhpValue::Str(v.clone())))
                .collect(),
        ),
        "links" => {
            let mut by_rel: indexmap::IndexMap<String, Vec<PhpValue>> = indexmap::IndexMap::new();
            for link in &r.links {
                let mut attributes = vec![];
                if link.embeddable {
                    attributes.push((Key::Str("embeddable".into()), PhpValue::Bool(true)));
                }
                by_rel
                    .entry(link.rel.clone())
                    .or_default()
                    .push(PhpValue::Array(vec![
                        (Key::Str("href".into()), PhpValue::Str(link.href.clone())),
                        (Key::Str("attributes".into()), PhpValue::Array(attributes)),
                    ]));
            }
            PhpValue::Array(
                by_rel
                    .into_iter()
                    .map(|(rel, list)| {
                        let list = list
                            .into_iter()
                            .enumerate()
                            .map(|(i, v)| (Key::Int(i as i64), v))
                            .collect();
                        (Key::Str(rel), PhpValue::Array(list))
                    })
                    .collect(),
            )
        }
        other => {
            return Err(NativeError::throw(
                "LogicException",
                format!("unknown response field {other}"),
            ));
        }
    })
}

fn native_bind(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    let store = BINDINGS.with(|b| b.borrow().clone()).ok_or_else(|| {
        NativeError::throw(REGISTRATION_EXCEPTION, "REST bindings are not available")
    })?;
    let operation = arg_text(args, 0);
    let methods = match args.get(3) {
        Some(PhpValue::Array(items)) => items
            .iter()
            .map(|(_, v)| plain(Some(v)))
            .collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };
    let value = Value::map([
        ("namespace", Value::from(arg_text(args, 1).as_str())),
        ("route", Value::from(arg_text(args, 2).as_str())),
        ("methods", Value::List(methods)),
    ]);
    // New-style bindings name a versioned namespace; WordPress's looser rule is for legacy routes only.
    let binding = RestBinding::from_value(&value)
        .and_then(|b| {
            if b.is_versioned() {
                Ok(b)
            } else {
                Err("namespace must be vendor/version (such as acme/v1)".to_owned())
            }
        })
        .map_err(|why| {
            NativeError::throw(
                REGISTRATION_EXCEPTION,
                format!("{operation} cannot be bound on REST: {why}"),
            )
        })?;
    store.bind(&operation, REST, binding.to_value());
    Ok(PhpValue::Null)
}

/// The native area that gives PHP `Rest::bind` and the REST proxies.
pub struct RestArea;

impl RestArea {
    /// The area writing `Rest::bind` bindings to `bindings`.
    pub fn new(bindings: Rc<dyn BindingStore>) -> RestArea {
        BINDINGS.with(|b| *b.borrow_mut() = Some(bindings));
        RestArea
    }

    /// The service the shim's natives (`rest_do_request`, legacy routes) reach the REST server through.
    pub fn with_service(self, service: Rc<crate::RestService>) -> Self {
        SERVICE.with(|s| *s.borrow_mut() = Some(service));
        self
    }
}

/// `SpeedySpec\Rest\Native\admin_cors`, the admin API's CORS callback on `rest_pre_serve_request`.
fn native_admin_cors(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    match SERVICE.with(|s| s.borrow().clone()) {
        Some(service) => crate::cors::admin_cors(&service, args),
        None => Ok(args.first().cloned().unwrap_or(PhpValue::Bool(false))),
    }
}

/// `SpeedySpec\Rest\Native\admin_jsonp`, JSONP off for the admin API on `rest_jsonp_enabled`.
fn native_admin_jsonp(args: &[PhpValue]) -> Result<PhpValue, NativeError> {
    crate::cors::admin_jsonp(args)
}

type NativeFn = fn(&[PhpValue]) -> Result<PhpValue, NativeError>;

impl NativeArea for RestArea {
    fn functions(&self) -> Vec<FunctionBuilder<'static>> {
        let entries: [(&str, NativeFn); 11] = [
            ("legacy_reset", native_legacy_reset),
            ("dispatch", native_dispatch),
            ("routes", native_routes),
            ("namespaces", native_namespaces),
            ("legacy_register", native_legacy_register),
            ("request_get", native_request_get),
            ("request_set", native_request_set),
            ("response_get", native_response_get),
            ("bind", native_bind),
            ("admin_cors", native_admin_cors),
            ("admin_jsonp", native_admin_jsonp),
        ];
        entries
            .into_iter()
            .map(|(name, f)| native::function(&format!("{NATIVE}{name}"), f))
            .collect()
    }

    fn request_start(&self) {
        if let Err(err) = speedyspec_php::eval("speedyspec://rest", FACADE) {
            eprintln!("speedyspec_wordpress: declaring SpeedySpec\\Rest failed: {err}");
        }
        let declared = speedyspec_php::call(
            &PhpValue::Str("class_exists".into()),
            &[
                PhpValue::Str("WP_REST_Server".into()),
                PhpValue::Bool(false),
            ],
        );
        if !matches!(declared, Ok(PhpValue::Bool(true))) {
            for (label, source) in [
                ("speedyspec://rest/trunk-server", TRUNK_SERVER),
                ("speedyspec://rest/server", SHIM_SERVER),
            ] {
                if let Err(err) = speedyspec_php::eval(label, source) {
                    eprintln!("speedyspec_wordpress: declaring {label} failed: {err}");
                }
            }
        }
        // Before WordPress loads, so no REST response is served without it (the hook functions are native).
        if let Some(service) = SERVICE.with(|s| s.borrow().clone()) {
            crate::cors::ensure_hook(&service);
        }
    }

    fn request_end(&self) {
        handles::clear();
        crate::legacy::reset();
        LEGACY_HOOKED.with(|h| h.set(false));
        crate::cors::request_end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A response's data reaches PHP as `rest_ensure_response()` gets it from WordPress: an empty map is an object
    /// (`{}` once encoded, as the native encoder writes it), an empty list an array; a map with entries and a list
    /// keep `to_php()`'s shape.
    #[test]
    fn empty_maps_in_response_data_are_objects() {
        let object = || PhpValue::Str("{object}".into());
        let data = Value::map([
            ("boxes", Value::map(Vec::<(&str, Value)>::new())),
            ("widgets", Value::List(Vec::new())),
            (
                "layout",
                Value::map([("contexts", Value::map(Vec::<(&str, Value)>::new()))]),
            ),
            (
                "items",
                Value::List(vec![Value::map(Vec::<(&str, Value)>::new())]),
            ),
        ]);
        assert_eq!(
            data_to_php(&data, &object),
            PhpValue::Array(vec![
                (Key::Str("boxes".into()), object()),
                (Key::Str("widgets".into()), PhpValue::Array(Vec::new())),
                (
                    Key::Str("layout".into()),
                    PhpValue::Array(vec![(Key::Str("contexts".into()), object())]),
                ),
                (
                    Key::Str("items".into()),
                    PhpValue::Array(vec![(Key::Int(0), object())]),
                ),
            ])
        );
        assert_eq!(
            data_to_php(&Value::from("x"), &object),
            to_php(&Value::from("x"))
        );
        assert_eq!(
            data_to_php(&Value::map(Vec::<(&str, Value)>::new()), &object),
            object()
        );
    }
}
