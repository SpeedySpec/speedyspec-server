//! A content route's arguments, read and checked as WordPress's REST server reads and checks a route's `args` before
//! its permission callback runs (`WP_REST_Request::has_valid_params()`, then `sanitize_params()`).
//!
//! - Each argument is read in the request's parameter order: the body, the query, the route's path parameters, the
//!   default (`get_parameter_order()`); `null` is absent there, as `isset()` has it.
//! - A required argument that is absent answers `rest_missing_callback_param`, every one at once.
//! - Then each argument's own validate callback ([`ArgSpec::validate`], e.g. `validate_screen`) runs on its value,
//!   the default included; every refusal is answered at once (`rest_invalid_param`).
//! - Then every value the request sent (and every default) of an argument with a type is validated against it and
//!   sanitized (`rest_parse_request_arg()`); every refusal is answered at once.
//!
//! Patterns: Interpreter (an [`ArgSpec`] list is the route's argument schema, read by [`parse_args`]); Strategy (a
//! route's own validate callback, [`ArgValidator`]).

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply};
use speedyspec_admin_shell::errors::{InvalidParam, error_reply};
use speedyspec_operation_contracts::Value;

use crate::ContentPorts;
use crate::errors::{failed, missing_params, refused_params};
use crate::php::{float_string, int, numeric, scalar_string};

/// An argument's `type`.
#[derive(Clone, Debug, PartialEq)]
pub enum ArgType {
    /// No `type`: read as sent, never sanitized.
    Any,
    String,
    Integer,
    Number,
    Boolean,
    Null,
    Object,
    /// An array, its items of the given type when there is one (`items`).
    Array(Option<Box<ArgType>>),
    /// A list of types (`array( 'string', 'integer' )`): the first the value is, as `rest_get_best_type_for_value()`
    /// picks it.
    Types(Vec<ArgType>),
    /// An object with `properties`, each of its own type, and `'additionalProperties' => false`: a property outside
    /// them is refused (`rest_additional_properties_forbidden`).
    Shape(Vec<(String, ArgType)>),
}

impl ArgType {
    /// The type's name in WordPress's messages: `string`, or `string,integer` for a list.
    fn name(&self) -> String {
        match self {
            ArgType::Any => String::new(),
            ArgType::String => "string".into(),
            ArgType::Integer => "integer".into(),
            ArgType::Number => "number".into(),
            ArgType::Boolean => "boolean".into(),
            ArgType::Null => "null".into(),
            ArgType::Object | ArgType::Shape(_) => "object".into(),
            ArgType::Array(_) => "array".into(),
            ArgType::Types(types) => types
                .iter()
                .map(ArgType::name)
                .collect::<Vec<_>>()
                .join(","),
        }
    }

    /// Whether `value` is of this (single) type, as `rest_get_best_type_for_value()`'s checks have it.
    fn holds(&self, value: &Value) -> bool {
        match self {
            ArgType::Any | ArgType::Types(_) => false,
            ArgType::String => matches!(value, Value::String(_)),
            ArgType::Integer => is_integer(value),
            ArgType::Number => numeric(value).is_some(),
            ArgType::Boolean => is_boolean(value),
            ArgType::Null => matches!(value, Value::Null),
            ArgType::Object | ArgType::Shape(_) => is_object(value),
            ArgType::Array(_) => is_array(value),
        }
    }

    /// The single type `value` is checked against: this one, or the best of a list (`None`: none fits).
    fn resolve(&self, value: &Value) -> Option<&ArgType> {
        let ArgType::Types(types) = self else {
            return Some(self);
        };
        if matches!(value, Value::String(s) if s.is_empty()) && types.contains(&ArgType::String) {
            return types.iter().find(|t| **t == ArgType::String);
        }
        types.iter().find(|t| t.holds(value))
    }
}

/// Why a route's own validate callback refused a value.
pub enum ArgRefusal {
    /// It returned a `WP_Error`: the parameter's message and details are that error's.
    Invalid(Box<InvalidParam>),
    /// It returned `false`: "Invalid parameter.", with no details.
    Refused,
    /// It failed (plugin code it ran threw or died): the route answers that.
    Failed(AdminError),
}

/// A route's own `validate_callback( $value, $request, $param )`.
pub type ArgValidator = Rc<dyn Fn(&ContentPorts, &Value, &str) -> Result<(), ArgRefusal>>;

/// One argument of a route, as its `args` entry declares it.
#[derive(Clone)]
pub struct ArgSpec {
    pub name: String,
    pub kind: ArgType,
    pub required: bool,
    pub default: Option<Value>,
    /// `enum`: the strings the value must be one of (none: any).
    pub enumeration: Vec<String>,
    /// `minimum`, for a number.
    pub minimum: Option<i64>,
    /// `validate_callback`.
    pub validate: Option<ArgValidator>,
}

impl ArgSpec {
    /// An optional argument of `kind`, with no default.
    pub fn new(name: &str, kind: ArgType) -> Self {
        ArgSpec {
            name: name.to_owned(),
            kind,
            required: false,
            default: None,
            enumeration: Vec::new(),
            minimum: None,
            validate: None,
        }
    }

    /// `'required' => true`.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    /// `'default' => $value`.
    pub fn default(mut self, value: Value) -> Self {
        self.default = Some(value);
        self
    }

    /// `'enum' => $values`.
    pub fn one_of(mut self, values: &[&str]) -> Self {
        self.enumeration = values.iter().map(|v| (*v).to_owned()).collect();
        self
    }

    /// `'minimum' => $minimum`.
    pub fn minimum(mut self, minimum: i64) -> Self {
        self.minimum = Some(minimum);
        self
    }

    /// `'validate_callback' => $validate`.
    pub fn validate(mut self, validate: ArgValidator) -> Self {
        self.validate = Some(validate);
        self
    }
}

/// A route's arguments after [`parse_args`]: each as `$request[ $name ]` reads it, sanitized; an argument the request
/// did not send and that has no default is absent.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Args(pub IndexMap<String, Value>);

impl Args {
    /// `$request[ $name ]`.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    /// `$request[ $name ]`, when it is a string.
    pub fn str(&self, name: &str) -> Option<&str> {
        match self.get(name) {
            Some(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    /// `$request[ $name ]`, when it is an integer.
    pub fn int(&self, name: &str) -> Option<i64> {
        match self.get(name) {
            Some(Value::Int(i)) => Some(*i),
            _ => None,
        }
    }

    /// `$request[ $name ]`, when it is a boolean.
    pub fn bool(&self, name: &str) -> Option<bool> {
        match self.get(name) {
            Some(Value::Bool(b)) => Some(*b),
            _ => None,
        }
    }
}

/// Reads and checks `call`'s arguments against `specs`, as the REST server does before the permission callback.
/// `Err` is the reply: `rest_missing_callback_param` or `rest_invalid_param` (400), or what a failed validate
/// callback answers.
pub fn parse_args(
    ports: &ContentPorts,
    call: &AdminCall,
    specs: &[ArgSpec],
) -> Result<Args, AdminReply> {
    // get_parameter_order(): the body, the query, the route's own parameters, the defaults.
    let mut sources: Vec<IndexMap<String, Value>> = vec![
        match &call.body {
            Value::Map(map) => map.clone(),
            _ => IndexMap::new(),
        },
        call.query
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        call.path_params
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        specs
            .iter()
            .filter_map(|s| s.default.clone().map(|d| (s.name.clone(), d)))
            .collect(),
    ];

    let missing: Vec<&str> = specs
        .iter()
        .filter(|s| s.required && param(&sources, &s.name).is_none())
        .map(|s| s.name.as_str())
        .collect();
    if !missing.is_empty() {
        return Err(missing_params(ports, &missing));
    }

    // has_valid_params(): each argument's own validate callback.
    let mut invalid = Refusals::default();
    for spec in specs {
        let (Some(validate), Some(value)) = (&spec.validate, param(&sources, &spec.name)) else {
            continue;
        };
        match validate(ports, value, &spec.name) {
            Ok(()) => {}
            Err(ArgRefusal::Invalid(p)) => invalid.add(&spec.name, p.message.clone(), Some(*p)),
            Err(ArgRefusal::Refused) => invalid.add(
                &spec.name,
                ports.helpers.translate("Invalid parameter."),
                None,
            ),
            Err(ArgRefusal::Failed(e)) => return Err(error_reply(e)),
        }
    }
    if !invalid.is_empty() {
        return Err(invalid.reply(ports));
    }

    // sanitize_params(): every value sent (and every default) of a typed argument.
    for source in &mut sources {
        for (key, value) in source.iter_mut() {
            let Some(spec) = specs.iter().find(|s| s.name == *key) else {
                continue;
            };
            if spec.kind == ArgType::Any {
                continue;
            }
            match parse_value(ports, value, spec) {
                Ok(Ok(sanitized)) => *value = sanitized,
                Ok(Err(p)) => invalid.add(key, p.message.clone(), Some(p)),
                Err(e) => return Err(error_reply(e)),
            }
        }
    }
    if !invalid.is_empty() {
        return Err(invalid.reply(ports));
    }

    Ok(Args(
        specs
            .iter()
            .filter_map(|s| param(&sources, &s.name).map(|v| (s.name.clone(), v.clone())))
            .collect(),
    ))
}

/// `get_param( $key )`: the first source that has it set (not `null`).
fn param<'a>(sources: &'a [IndexMap<String, Value>], key: &str) -> Option<&'a Value> {
    sources
        .iter()
        .find_map(|source| source.get(key).filter(|v| !matches!(v, Value::Null)))
}

/// The refused parameters, in the order they were first refused: each one's message and, for a `WP_Error`, its
/// details.
#[derive(Default)]
struct Refusals(IndexMap<String, (String, Option<InvalidParam>)>);

impl Refusals {
    fn add(&mut self, name: &str, message: String, detail: Option<InvalidParam>) {
        self.0.insert(name.to_owned(), (message, detail));
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn reply(&self, ports: &ContentPorts) -> AdminReply {
        let entries: Vec<(&str, &str, Option<&InvalidParam>)> = self
            .0
            .iter()
            .map(|(name, (message, detail))| (name.as_str(), message.as_str(), detail.as_ref()))
            .collect();
        refused_params(ports, &entries)
    }
}

/// `rest_parse_request_arg()`: `value` validated against `spec` (`rest_validate_value_from_schema()`), then
/// sanitized (`rest_sanitize_value_from_schema()`). The inner `Err` is the refusal; the outer one a hook that failed
/// while the refusal's words were built.
fn parse_value(
    ports: &ContentPorts,
    value: &Value,
    spec: &ArgSpec,
) -> Result<Result<Value, InvalidParam>, AdminError> {
    if let Err(refusal) = validate_type(ports, value, &spec.kind, spec.minimum, &spec.name) {
        return Ok(Err(*refusal));
    }
    if !spec.enumeration.is_empty() {
        let sanitized = sanitize(value, &spec.kind);
        let found = spec
            .enumeration
            .iter()
            .any(|e| matches!(&sanitized, Value::String(s) if s == e));
        if !found {
            return not_in_enum(ports, &spec.name, &spec.enumeration).map(Err);
        }
    }
    Ok(Ok(sanitize(value, &spec.kind)))
}

/// `rest_invalid_type`: "%1$s is not of type %2$s.", with `data.param`.
fn invalid_type(ports: &ContentPorts, param: &str, kind: &str) -> Box<InvalidParam> {
    Box::new(InvalidParam {
        name: param.to_owned(),
        code: "rest_invalid_type".to_owned(),
        message: ports
            .helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", param, 1)
            .replacen("%2$s", kind, 1),
        data: Value::map([("param", Value::from(param))]),
    })
}

/// `rest_validate_value_from_schema()` for the type (and `minimum`) of a value.
fn validate_type(
    ports: &ContentPorts,
    value: &Value,
    kind: &ArgType,
    minimum: Option<i64>,
    param: &str,
) -> Result<(), Box<InvalidParam>> {
    let Some(resolved) = kind.resolve(value) else {
        return Err(invalid_type(ports, param, &kind.name()));
    };
    match resolved {
        ArgType::Any | ArgType::Types(_) => Ok(()),
        ArgType::Integer | ArgType::Number => {
            let Some(number) = numeric(value) else {
                return Err(invalid_type(ports, param, &resolved.name()));
            };
            if let Some(minimum) = minimum
                && number < minimum as f64
            {
                return Err(Box::new(InvalidParam {
                    name: param.to_owned(),
                    code: "rest_out_of_bounds".to_owned(),
                    message: ports
                        .helpers
                        .translate("%1$s must be greater than or equal to %2$d")
                        .replacen("%1$s", param, 1)
                        .replacen("%2$d", &minimum.to_string(), 1),
                    data: Value::Null,
                }));
            }
            if *resolved == ArgType::Integer && !is_integer(value) {
                return Err(invalid_type(ports, param, "integer"));
            }
            Ok(())
        }
        ArgType::Shape(properties) => {
            if !is_object(value) {
                return Err(invalid_type(ports, param, "object"));
            }
            // rest_validate_object_value_from_schema(): each property by its own schema, in the value's order.
            for (property, item) in object_entries(value) {
                match properties.iter().find(|(name, _)| *name == property) {
                    Some((_, kind)) => {
                        validate_type(ports, &item, kind, None, &format!("{param}[{property}]"))?
                    }
                    None => {
                        return Err(Box::new(InvalidParam {
                            name: param.to_owned(),
                            code: "rest_additional_properties_forbidden".to_owned(),
                            message: ports
                                .helpers
                                .translate("%1$s is not a valid property of Object.")
                                .replacen("%1$s", &property, 1),
                            data: Value::Null,
                        }));
                    }
                }
            }
            Ok(())
        }
        ArgType::Array(items) => {
            if !is_array(value) {
                return Err(invalid_type(ports, param, "array"));
            }
            if let Some(items) = items {
                for (index, item) in array_items(value).iter().enumerate() {
                    validate_type(ports, item, items, None, &format!("{param}[{index}]"))?;
                }
            }
            Ok(())
        }
        single => {
            if single.holds(value) {
                Ok(())
            } else {
                Err(invalid_type(ports, param, &single.name()))
            }
        }
    }
}

/// `rest_sanitize_value_from_schema()` for a value of `kind` that passed validation.
fn sanitize(value: &Value, kind: &ArgType) -> Value {
    let Some(resolved) = kind.resolve(value) else {
        return Value::Null;
    };
    match resolved {
        ArgType::Any | ArgType::Types(_) => value.clone(),
        ArgType::Null => Value::Null,
        ArgType::Integer => Value::Int(int(value)),
        ArgType::Number => Value::Float(numeric(value).unwrap_or(0.0)),
        ArgType::Boolean => Value::Bool(sanitize_boolean(value)),
        ArgType::String => match scalar_string(value) {
            Some(s) => Value::String(s),
            None => value.clone(),
        },
        ArgType::Object => match value {
            Value::String(s) if s.is_empty() => Value::Map(IndexMap::new()),
            Value::List(_) | Value::Map(_) => value.clone(),
            _ => Value::Map(IndexMap::new()),
        },
        ArgType::Shape(properties) => Value::Map(
            object_entries(value)
                .into_iter()
                .filter_map(|(property, item)| {
                    properties
                        .iter()
                        .find(|(name, _)| *name == property)
                        .map(|(_, kind)| (property, sanitize(&item, kind)))
                })
                .collect(),
        ),
        ArgType::Array(items) => {
            let values = array_items(value);
            Value::List(match items {
                Some(items) => values.iter().map(|v| sanitize(v, items)).collect(),
                None => values,
            })
        }
    }
}

/// `rest_validate_enum()`'s refusal: "%1$s is not %2$s." for one value, else "%1$s is not one of %2$l." (the values
/// joined as `wp_sprintf_l()` joins them).
fn not_in_enum(
    ports: &ContentPorts,
    param: &str,
    values: &[String],
) -> Result<InvalidParam, AdminError> {
    let message = if let [only] = values {
        ports
            .helpers
            .translate("%1$s is not %2$s.")
            .replacen("%1$s", param, 1)
            .replacen("%2$s", only, 1)
    } else {
        let list = sprintf_list(ports, values)?;
        ports
            .helpers
            .translate("%1$s is not one of %2$l.")
            .replacen("%1$s", param, 1)
            .replacen("%2$l", &list, 1)
    };
    Ok(InvalidParam {
        name: param.to_owned(),
        code: "rest_not_in_enum".to_owned(),
        message,
        data: Value::Null,
    })
}

/// `wp_sprintf_l( '%l', $values )`: the values joined with the translated separators, after the `wp_sprintf_l`
/// filter.
fn sprintf_list(ports: &ContentPorts, values: &[String]) -> Result<String, AdminError> {
    let separator = |pattern: &str| {
        ports
            .helpers
            .translate(pattern)
            .replacen("%1$s", "", 1)
            .replacen("%2$s", "", 1)
    };
    let defaults = Value::map([
        ("between", Value::from(separator("%1$s, %2$s"))),
        ("between_last_two", Value::from(separator("%1$s, and %2$s"))),
        ("between_only_two", Value::from(separator("%1$s and %2$s"))),
    ]);
    let l = ports
        .hooks
        .apply_filters("wp_sprintf_l", &[defaults])
        .map_err(|f| failed(ports, f))?;
    let part = |key: &str| l.get(key).and_then(scalar_string).unwrap_or_default();
    let mut rest = values.iter();
    let mut result = rest.next().cloned().unwrap_or_default();
    if values.len() == 2 {
        result.push_str(&part("between_only_two"));
        result.push_str(&values[1]);
        return Ok(result);
    }
    let remaining: Vec<&String> = rest.collect();
    for (i, value) in remaining.iter().enumerate() {
        let key = if i + 1 == remaining.len() {
            "between_last_two"
        } else {
            "between"
        };
        result.push_str(&part(key));
        result.push_str(value);
    }
    Ok(result)
}

/// `rest_is_integer()`.
fn is_integer(value: &Value) -> bool {
    match value {
        Value::Int(_) => true,
        Value::String(s) => {
            let t = s.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
            let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
            (!digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()))
                || numeric(value).is_some_and(|f| f.floor() == f)
        }
        _ => numeric(value).is_some_and(|f| f.floor() == f),
    }
}

/// `rest_is_boolean()`.
fn is_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::String(s) => matches!(s.to_lowercase().as_str(), "false" | "true" | "0" | "1"),
        Value::Int(i) => *i == 0 || *i == 1,
        _ => false,
    }
}

/// `rest_sanitize_boolean()`.
fn sanitize_boolean(value: &Value) -> bool {
    match value {
        Value::String(s) => {
            let s = s.to_lowercase();
            !(s.is_empty() || s == "false" || s == "0")
        }
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Null => false,
        Value::List(items) => !items.is_empty(),
        Value::Map(map) => !map.is_empty(),
        Value::Binary(b) => !b.is_empty() && b.as_slice() != b"0",
        Value::DateTime(_) => true,
    }
}

/// `rest_is_object()`.
fn is_object(value: &Value) -> bool {
    matches!(value, Value::List(_) | Value::Map(_))
        || matches!(value, Value::String(s) if s.is_empty())
}

/// `rest_sanitize_object( $value )`'s entries: an array's, by key (a list's by index); none for `''` or anything
/// else.
fn object_entries(value: &Value) -> Vec<(String, Value)> {
    match value {
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::List(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

/// `rest_is_array()`: a list, a map whose keys are all integers, or a scalar read as `wp_parse_list()` reads it.
fn is_array(value: &Value) -> bool {
    match value {
        Value::List(_) => true,
        Value::Map(map) => map.keys().all(|k| crate::php::integer_key(k).is_some()),
        other => scalar_string(other).is_some(),
    }
}

/// `rest_sanitize_array()`: a scalar split as `wp_parse_list()` splits it, an array's values.
fn array_items(value: &Value) -> Vec<Value> {
    match value {
        Value::List(items) => items.clone(),
        Value::Map(map) => map.values().cloned().collect(),
        Value::Float(f) => parse_list(&float_string(*f)),
        other => match scalar_string(other) {
            Some(s) => parse_list(&s),
            None => Vec::new(),
        },
    }
}

/// `wp_parse_list( $s )`: split at runs of whitespace and commas, empty parts dropped.
fn parse_list(s: &str) -> Vec<Value> {
    s.split(|c: char| c == ',' || c.is_ascii_whitespace() || c == '\x0b')
        .filter(|part| !part.is_empty())
        .map(Value::from)
        .collect()
}
