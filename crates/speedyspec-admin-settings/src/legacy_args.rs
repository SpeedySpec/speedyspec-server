//! The `legacy` and `legacyNames` arguments: the controls plugins added to a screen, parsed as PHP parses a posted
//! form (the reference's `parse_legacy_values()` and `parse_legacy_names()`), and the conversions between request
//! values and PHP values.

use indexmap::IndexMap;
use speedyspec_admin_contracts::FormPost;
use speedyspec_admin_shell::form_values;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_options_contracts::php_string;

/// `parse_str()` over each `{name, value}` pair, `rawurlencode`d: `acme[color]` nests and `acme[]` appends, as in
/// `$_POST`. A pair that is not a map with a non-empty string `name` and a non-null `value` is skipped; the value is
/// `(string)`-cast.
pub fn parse_legacy_values(pairs: &[Value]) -> IndexMap<String, Value> {
    let fields = pairs
        .iter()
        .filter_map(|pair| {
            let (Some(Value::String(name)), Some(value)) = (pair.get("name"), pair.get("value"))
            else {
                return None;
            };
            if name.is_empty() || matches!(value, Value::Null) {
                return None;
            }
            Some((name.clone(), php_text(value)))
        })
        .collect();
    parsed(fields)
        .into_iter()
        .map(|(name, value)| (name, neutral(&value)))
        .collect()
}

/// The option names of the plugins' controls (`acme[color]` and `acme[]` name `acme`): `parse_str()`'s keys over
/// each non-empty string name, `rawurlencode`d.
pub fn parse_legacy_names(names: &[Value]) -> Vec<String> {
    let fields = names
        .iter()
        .filter_map(|name| match name {
            Value::String(name) if !name.is_empty() => Some((name.clone(), String::new())),
            _ => None,
        })
        .collect();
    parsed(fields).into_iter().map(|(name, _)| name).collect()
}

/// Why an argument fails its schema, as `rest_validate_value_from_schema()` reports it: the error's code, message and
/// data (`null` when it has none).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SchemaError {
    pub code: &'static str,
    pub message: String,
    pub data: Value,
}

/// `legacy` against the reference's schema: an array of objects with the string properties `name` and `value`, both
/// required, and no other. `translate` is `__()`.
pub(crate) fn validate_legacy(
    value: &Value,
    translate: &dyn Fn(&str) -> String,
) -> Result<(), SchemaError> {
    let param = "legacy";
    let items = rest_list(value).ok_or_else(|| not_of_type(param, "array", translate))?;
    for (index, item) in items.iter().enumerate() {
        let param = format!("{param}[{index}]");
        let properties: Vec<(String, &Value)> = match item {
            Value::Map(entries) => entries.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::List(entries) => entries
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            // `rest_is_object( '' )`: an empty object.
            Value::String(s) if s.is_empty() => Vec::new(),
            _ => return Err(not_of_type(&param, "object", translate)),
        };
        for required in ["name", "value"] {
            if !properties.iter().any(|(name, _)| name == required) {
                return Err(SchemaError {
                    code: "rest_property_required",
                    message: translate("%1$s is a required property of %2$s.")
                        .replace("%1$s", required)
                        .replace("%2$s", &param),
                    data: Value::Null,
                });
            }
        }
        for (name, value) in properties {
            if name != "name" && name != "value" {
                return Err(SchemaError {
                    code: "rest_additional_properties_forbidden",
                    message: translate("%1$s is not a valid property of Object.")
                        .replace("%1$s", &name),
                    data: Value::Null,
                });
            }
            if !matches!(value, Value::String(_)) {
                return Err(not_of_type(
                    &format!("{param}[{name}]"),
                    "string",
                    translate,
                ));
            }
        }
    }
    Ok(())
}

/// `legacyNames` against the reference's schema: an array of strings.
pub(crate) fn validate_legacy_names(
    value: &Value,
    translate: &dyn Fn(&str) -> String,
) -> Result<(), SchemaError> {
    let param = "legacyNames";
    let items = rest_list(value).ok_or_else(|| not_of_type(param, "array", translate))?;
    match items
        .iter()
        .position(|item| !matches!(item, Value::String(_)))
    {
        Some(index) => Err(not_of_type(
            &format!("{param}[{index}]"),
            "string",
            translate,
        )),
        None => Ok(()),
    }
}

/// The type of a scalar argument (`type` in its schema): one type, or a list of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgKind {
    String,
    Integer,
    Number,
    Boolean,
    /// `['integer', 'string']`.
    IntegerOrString,
    /// `['string', 'integer']`.
    StringOrInteger,
    /// `['string', 'integer', 'boolean']`.
    StringIntegerOrBoolean,
    /// `object` whose `additionalProperties` are strings (`{ "type": "string" }`), each checked as `{param}[{key}]`.
    StringMap,
}

impl ArgKind {
    /// The type as an error message names it (a list as `implode( ',', $types )`).
    fn name(self) -> &'static str {
        match self {
            ArgKind::String => "string",
            ArgKind::Integer => "integer",
            ArgKind::Number => "number",
            ArgKind::Boolean => "boolean",
            ArgKind::IntegerOrString => "integer,string",
            ArgKind::StringOrInteger => "string,integer",
            ArgKind::StringIntegerOrBoolean => "string,integer,boolean",
            ArgKind::StringMap => "object",
        }
    }

    /// The type `value` is checked and sanitized as: the type itself, or for a list
    /// `rest_handle_multi_type_schema()`'s best type (`''` is a string when the list has one, else the first type in
    /// the list's order that `value` is); `None` when the list has none.
    fn resolve(self, value: &Value) -> Option<ArgKind> {
        let types: &[ArgKind] = match self {
            ArgKind::IntegerOrString => &[ArgKind::Integer, ArgKind::String],
            ArgKind::StringOrInteger => &[ArgKind::String, ArgKind::Integer],
            ArgKind::StringIntegerOrBoolean => {
                &[ArgKind::String, ArgKind::Integer, ArgKind::Boolean]
            }
            single => return Some(single),
        };
        if matches!(value, Value::String(s) if s.is_empty()) {
            return Some(ArgKind::String);
        }
        types.iter().copied().find(|kind| match kind {
            // `rest_is_integer()`.
            ArgKind::Integer => numeric(value).is_some_and(|n| is_rest_integer(value, n)),
            ArgKind::Boolean => is_rest_boolean(value),
            // `is_string()`.
            _ => matches!(value, Value::String(_)),
        })
    }
}

/// A `pattern` the settings routes declare, as `rest_validate_json_schema_pattern()` matches it (PCRE, `u` flag).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArgPattern {
    /// `^$`: the empty value of a cleared input. PCRE's `$` also matches before a final newline, so `"\n"` matches.
    Empty,
}

impl ArgPattern {
    /// The pattern as the schema gives it (and the refusal names it).
    pub fn source(self) -> &'static str {
        match self {
            ArgPattern::Empty => "^$",
        }
    }

    fn matches(self, text: &str) -> bool {
        match self {
            ArgPattern::Empty => text.is_empty() || text == "\n",
        }
    }
}

/// A scalar argument's schema, as a route's `args` declare it (Value Object): its type and the keywords the settings
/// routes use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArgSchema {
    pub kind: ArgKind,
    /// `description`, untranslated.
    pub description: &'static str,
    /// `maxLength` (strings).
    pub max_length: Option<usize>,
    /// `minimum` (numbers and integers).
    pub minimum: Option<i64>,
    /// `maximum` (numbers and integers).
    pub maximum: Option<i64>,
    /// `pattern` (strings).
    pub pattern: Option<ArgPattern>,
    /// `enum`, of strings.
    pub enum_values: Option<&'static [&'static str]>,
    /// `required`: a request without the argument (or with it null) is refused with `rest_missing_callback_param`.
    pub required: bool,
}

impl ArgSchema {
    /// A schema of `kind` with no keyword but its description.
    pub const fn of(kind: ArgKind, description: &'static str) -> ArgSchema {
        ArgSchema {
            kind,
            description,
            max_length: None,
            minimum: None,
            maximum: None,
            pattern: None,
            enum_values: None,
            required: false,
        }
    }
}

/// `wp_sprintf( $format, ...$args )`, which the `enum` refusal formats its list of values with (`%l`).
pub(crate) type WpSprintf<'a> = &'a dyn Fn(&str, &[HookValue]) -> String;

/// `rest_validate_value_from_schema( $value, $schema, $param )` for a scalar schema: the type (a list's best type,
/// then `rest_is_boolean()`, `is_numeric()` and `rest_is_integer()`, `is_string()`), then `minimum`/`maximum`,
/// `maxLength` and `pattern`, then `enum`, with the reference's codes and messages. `translate` is `__()`, `plural` is
/// `_n()`, `sprintf` is `wp_sprintf()`.
pub(crate) fn validate_value(
    value: &Value,
    schema: &ArgSchema,
    param: &str,
    translate: &dyn Fn(&str) -> String,
    plural: &dyn Fn(&str, &str, i64) -> String,
    sprintf: WpSprintf<'_>,
) -> Result<(), SchemaError> {
    let invalid_type = |kind: ArgKind| not_of_type(param, kind.name(), translate);
    let Some(kind) = schema.kind.resolve(value) else {
        return Err(invalid_type(schema.kind));
    };
    match kind {
        ArgKind::Boolean => {
            if !is_rest_boolean(value) {
                return Err(invalid_type(kind));
            }
        }
        ArgKind::String => {
            let Value::String(text) = value else {
                return Err(invalid_type(kind));
            };
            if let Some(max) = schema.max_length
                && text.chars().count() > max
            {
                let max = max as i64;
                // `number_format_i18n()` of the settings routes' bounds (under 1000) is the number itself.
                return Err(SchemaError {
                    code: "rest_too_long",
                    message: plural(
                        "%1$s must be at most %2$s character long.",
                        "%1$s must be at most %2$s characters long.",
                        max,
                    )
                    .replacen("%1$s", param, 1)
                    .replacen("%2$s", &max.to_string(), 1),
                    data: Value::Null,
                });
            }
            if let Some(pattern) = schema.pattern
                && !pattern.matches(text)
            {
                return Err(SchemaError {
                    code: "rest_invalid_pattern",
                    message: translate("%1$s does not match pattern %2$s.")
                        .replacen("%1$s", param, 1)
                        .replacen("%2$s", pattern.source(), 1),
                    data: Value::Null,
                });
            }
        }
        ArgKind::Number | ArgKind::Integer => {
            let Some(number) = numeric(value) else {
                return Err(invalid_type(kind));
            };
            if let Some(message) = out_of_bounds(number, schema, param, translate) {
                return Err(SchemaError {
                    code: "rest_out_of_bounds",
                    message,
                    data: Value::Null,
                });
            }
            if kind == ArgKind::Integer && !is_rest_integer(value, number) {
                return Err(invalid_type(kind));
            }
        }
        ArgKind::StringMap => {
            let entries = rest_object(value).ok_or_else(|| invalid_type(kind))?;
            let property = ArgSchema::of(ArgKind::String, "");
            for (key, item) in &entries {
                let param = format!("{param}[{key}]");
                validate_value(item, &property, &param, translate, plural, sprintf)?;
            }
        }
        // `resolve()` answers one type.
        ArgKind::IntegerOrString | ArgKind::StringOrInteger | ArgKind::StringIntegerOrBoolean => {}
    }
    match schema.enum_values {
        Some(values) if !values.is_empty() => {
            not_in_enum(value, schema, values, param, translate, sprintf)
        }
        _ => Ok(()),
    }
}

/// `rest_validate_enum()`: the sanitized value must be one of `values` (`rest_are_values_equal()`: strictly equal).
fn not_in_enum(
    value: &Value,
    schema: &ArgSchema,
    values: &[&str],
    param: &str,
    translate: &dyn Fn(&str) -> String,
    sprintf: WpSprintf<'_>,
) -> Result<(), SchemaError> {
    if let Value::String(sanitized) = sanitize_value(value, schema)
        && values.contains(&sanitized.as_str())
    {
        return Ok(());
    }
    let param = HookValue::Str(param.to_owned());
    let message = match values {
        [only] => sprintf(
            &translate("%1$s is not %2$s."),
            &[param, HookValue::Str((*only).to_owned())],
        ),
        _ => {
            let list = values
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), HookValue::Str((*v).to_owned())))
                .collect();
            sprintf(
                &translate("%1$s is not one of %2$l."),
                &[param, HookValue::Array(list)],
            )
        }
    };
    Err(SchemaError {
        code: "rest_not_in_enum",
        message,
        data: Value::Null,
    })
}

/// `rest_sanitize_value_from_schema()` for a valid scalar: `(string)`, `(int)`, `(float)` or
/// `rest_sanitize_boolean()`, as its type (a list's best type; a value it has none for is kept as it is).
pub(crate) fn sanitize_value(value: &Value, schema: &ArgSchema) -> Value {
    match schema.kind.resolve(value) {
        None
        | Some(
            ArgKind::IntegerOrString | ArgKind::StringOrInteger | ArgKind::StringIntegerOrBoolean,
        ) => value.clone(),
        Some(ArgKind::String) => Value::String(php_text(value)),
        // `rest_sanitize_object()`, then each property as a string.
        Some(ArgKind::StringMap) => Value::Map(
            rest_object(value)
                .unwrap_or_default()
                .into_iter()
                .map(|(key, item)| (key, Value::String(php_text(&item))))
                .collect(),
        ),
        Some(ArgKind::Integer) => Value::Int(numeric(value).map_or(0, |n| n as i64)),
        Some(ArgKind::Number) => Value::Float(numeric(value).unwrap_or(0.0)),
        Some(ArgKind::Boolean) => Value::Bool(match value {
            Value::Bool(b) => *b,
            Value::String(s) if s.eq_ignore_ascii_case("false") => false,
            Value::String(s) => !s.is_empty() && s != "0",
            other => numeric(other).is_some_and(|n| n != 0.0),
        }),
    }
}

/// The `minimum`/`maximum` refusal of `rest_validate_number_value_from_schema()` (the settings routes declare no
/// exclusive bound).
fn out_of_bounds(
    number: f64,
    schema: &ArgSchema,
    param: &str,
    translate: &dyn Fn(&str) -> String,
) -> Option<String> {
    let format = |text: &str, bounds: &[i64]| {
        let mut message = translate(text).replacen("%1$s", param, 1);
        for (i, bound) in bounds.iter().enumerate() {
            message = message.replacen(&format!("%{}$d", i + 2), &bound.to_string(), 1);
        }
        message
    };
    match (schema.minimum, schema.maximum) {
        (Some(min), None) if number < min as f64 => {
            Some(format("%1$s must be greater than or equal to %2$d", &[min]))
        }
        (None, Some(max)) if number > max as f64 => {
            Some(format("%1$s must be less than or equal to %2$d", &[max]))
        }
        (Some(min), Some(max)) if number < min as f64 || number > max as f64 => Some(format(
            "%1$s must be between %2$d (inclusive) and %3$d (inclusive)",
            &[min, max],
        )),
        _ => None,
    }
}

/// `rest_is_boolean()`: a boolean, `true`/`false`/`1`/`0` in any case, or the integers 0 and 1.
fn is_rest_boolean(value: &Value) -> bool {
    match value {
        Value::Bool(_) => true,
        Value::String(s) => ["false", "true", "0", "1"].contains(&s.to_ascii_lowercase().as_str()),
        Value::Int(i) => *i == 0 || *i == 1,
        _ => false,
    }
}

/// `is_numeric()`, as the number: an integer, a float, or a numeric string (surrounding whitespace allowed).
pub(crate) fn numeric(value: &Value) -> Option<f64> {
    match value {
        Value::Int(i) => Some(*i as f64),
        Value::Float(f) => Some(*f),
        Value::String(s) => {
            let trimmed = s.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
            let numeric = trimmed.bytes().any(|b| b.is_ascii_digit())
                && trimmed
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
            numeric.then(|| trimmed.parse::<f64>().ok()).flatten()
        }
        _ => None,
    }
}

/// `rest_is_integer()`: an integer, a canonical integer string, or a numeric value with no fraction.
fn is_rest_integer(value: &Value, number: f64) -> bool {
    match value {
        Value::Int(_) => true,
        Value::String(s) => {
            let t = s.trim_matches([' ', '\t', '\n', '\r', '\x0B', '\x0C']);
            let digits = t.strip_prefix(['+', '-']).unwrap_or(t);
            (!digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
                || number == number.floor()
        }
        _ => number == number.floor(),
    }
}

/// `rest_invalid_type`: `{param} is not of type {kind}.`, with `data.param`.
fn not_of_type(param: &str, kind: &str, translate: &dyn Fn(&str) -> String) -> SchemaError {
    SchemaError {
        code: "rest_invalid_type",
        message: translate("%1$s is not of type %2$s.")
            .replace("%1$s", param)
            .replace("%2$s", kind),
        data: Value::map([("param", Value::from(param))]),
    }
}

/// `rest_is_array()` then `rest_sanitize_array()`: a list, a map with integer keys (its values), or a scalar split as
/// `wp_parse_list()` splits it (on commas and whitespace); `None` for anything else.
pub(crate) fn rest_list(value: &Value) -> Option<Vec<Value>> {
    let split = |text: &str| {
        text.split([',', ' ', '\t', '\n', '\x0b', '\x0c', '\r'])
            .filter(|part| !part.is_empty())
            .map(Value::from)
            .collect()
    };
    match value {
        Value::List(items) => Some(items.clone()),
        Value::Map(entries) => entries
            .keys()
            .all(|key| matches!(key_of(key), Key::Int(_)))
            .then(|| entries.values().cloned().collect()),
        // `wp_parse_list( $int )` keeps the integer's string whole.
        Value::Int(i) => Some(vec![Value::from(i.to_string())]),
        Value::Bool(_) | Value::Float(_) | Value::String(_) | Value::Binary(_) => {
            Some(split(&php_text(value)))
        }
        Value::Null | Value::DateTime(_) => None,
    }
}

/// `rest_is_object()` then `rest_sanitize_object()`: a map's entries, a list's by index (a PHP array), `''` as no entry;
/// `None` for anything else.
fn rest_object(value: &Value) -> Option<Vec<(String, Value)>> {
    match value {
        Value::Map(entries) => Some(
            entries
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
        ),
        Value::List(items) => Some(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v.clone()))
                .collect(),
        ),
        Value::String(s) if s.is_empty() => Some(Vec::new()),
        _ => None,
    }
}

/// `parse_str()` over `name=value` pairs whose parts were `rawurlencode`d: the names as PHP registers them.
fn parsed(fields: Vec<(String, String)>) -> Vec<(String, HookValue)> {
    form_values(&FormPost {
        fields,
        query: Default::default(),
    })
}

/// PHP's `(string)` cast of a request value (an array is `Array`, as PHP casts one, with a warning).
pub(crate) fn php_text(value: &Value) -> String {
    match php_string(&hook_value(value)) {
        Some(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        None => "Array".into(),
    }
}

/// A request value as PHP holds it: a list and a map are arrays (a canonical decimal key is an integer key).
pub(crate) fn hook_value(value: &Value) -> HookValue {
    match value {
        Value::Null => HookValue::Null,
        Value::Bool(b) => HookValue::Bool(*b),
        Value::Int(i) => HookValue::Int(*i),
        Value::Float(f) => HookValue::Float(*f),
        Value::String(s) => HookValue::Str(s.clone()),
        Value::Binary(b) => HookValue::Bytes(b.clone()),
        Value::DateTime(t) => HookValue::Str(t.to_string()),
        Value::List(items) => HookValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, v)| (Key::Int(i as i64), hook_value(v)))
                .collect(),
        ),
        Value::Map(entries) => HookValue::Array(
            entries
                .iter()
                .map(|(k, v)| (key_of(k), hook_value(v)))
                .collect(),
        ),
    }
}

/// A PHP value as a request value: an array with the keys 0, 1, … in order is a list (as `json_encode()` writes it),
/// any other array a map.
pub(crate) fn neutral(value: &HookValue) -> Value {
    match &*value.read() {
        HookValue::Null | HookValue::Opaque(_) => Value::Null,
        HookValue::Bool(b) => Value::Bool(*b),
        HookValue::Int(i) => Value::Int(*i),
        HookValue::Float(f) => Value::Float(*f),
        HookValue::Str(s) => Value::String(s.clone()),
        HookValue::Bytes(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        HookValue::Array(items) => {
            let list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| *k == Key::Int(i as i64));
            if list {
                Value::List(items.iter().map(|(_, v)| neutral(v)).collect())
            } else {
                Value::Map(
                    items
                        .iter()
                        .map(|(k, v)| (key_text(k), neutral(v)))
                        .collect(),
                )
            }
        }
    }
}

/// An array key as PHP makes it from a string: a canonical decimal integer is an integer key.
fn key_of(s: &str) -> Key {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let canonical = s == "0"
        || (!digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|b| b.is_ascii_digit()));
    match canonical.then(|| s.parse::<i64>().ok()).flatten() {
        Some(i) => Key::Int(i),
        None => Key::Str(s.to_owned()),
    }
}

fn key_text(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}
