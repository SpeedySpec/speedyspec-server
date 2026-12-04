//! The query variables and the small PHP rules the user query leans on.

use speedyspec_php_serialize::semantics::{
    array_merge, is_empty, to_array, to_php_int, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookApi, HookName};
use speedyspec_wp_users_contracts::UserError;

use crate::php::{hook_error, hs, hv, pv};

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn empty_array() -> PhpValue {
    PhpValue::Array(Vec::new())
}

/// `WP_User_Query::fill_query_vars( $args )` (L92-L127): RC2's 29 defaults in order, `blog_id` the current site,
/// then `wp_parse_args()`'s merge of `args` (already an array) over them.
pub fn fill_query_vars(args: PhpValue, blog_id: u64) -> PhpValue {
    let defaults: Vec<(PhpKey, PhpValue)> = [
        (
            "blog_id",
            PhpValue::Int(i64::try_from(blog_id).unwrap_or(i64::MAX)),
        ),
        ("role", s("")),
        ("role__in", empty_array()),
        ("role__not_in", empty_array()),
        ("capability", s("")),
        ("capability__in", empty_array()),
        ("capability__not_in", empty_array()),
        ("meta_key", s("")),
        ("meta_value", s("")),
        ("meta_compare", s("")),
        ("include", empty_array()),
        ("exclude", empty_array()),
        ("search", s("")),
        ("search_columns", empty_array()),
        ("orderby", s("login")),
        ("order", s("ASC")),
        ("offset", s("")),
        ("number", s("")),
        ("paged", PhpValue::Int(1)),
        ("count_total", PhpValue::Bool(true)),
        ("fields", s("all")),
        ("who", s("")),
        ("has_published_posts", PhpValue::Null),
        ("nicename", s("")),
        ("nicename__in", empty_array()),
        ("nicename__not_in", empty_array()),
        ("login", s("")),
        ("login__in", empty_array()),
        ("login__not_in", empty_array()),
        ("cache_results", PhpValue::Bool(true)),
    ]
    .into_iter()
    .map(|(name, value)| (PhpKey::Str(name.as_bytes().to_vec()), value))
    .collect();
    PhpValue::Array(array_merge(defaults, to_array(args)))
}

/// `WP_User_Query::parse_order( $order )` (L1114-L1124): `ASC` for a string that upper-cases to it, else `DESC`.
pub fn parse_order(order: &PhpValue) -> &'static str {
    match order {
        PhpValue::Str(s) if !is_empty(order) && s.eq_ignore_ascii_case(b"ASC") => "ASC",
        _ => "DESC",
    }
}

/// `sanitize_key( $key )` (formatting.php): a scalar lower-cased with only `[a-z0-9_-]` kept, else `''`, then the
/// `sanitize_key` filter with the raw key; the filter's answer as a string.
pub fn sanitize_key(key: &PhpValue, hooks: &dyn HookApi) -> Result<Vec<u8>, UserError> {
    let scalar = matches!(
        key,
        PhpValue::Bool(_) | PhpValue::Int(_) | PhpValue::Float(_) | PhpValue::Str(_)
    );
    let sanitized: Vec<u8> = if scalar {
        to_php_string(key)
            .to_ascii_lowercase()
            .into_iter()
            .filter(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'_' || *b == b'-')
            .collect()
    } else {
        Vec::new()
    };
    let answer = hooks
        .apply_filters(
            &HookName::from("sanitize_key"),
            hs(&sanitized),
            vec![hv(key)],
        )
        .map_err(hook_error)?;
    Ok(pv(&answer).map_or_else(Vec::new, |v| to_php_string(&v)))
}

/// `wp_parse_id_list( $input_list )` (functions.php): a non-array split on commas and whitespace, then
/// `array_unique( array_map( 'absint', … ) )`, in order.
pub fn parse_id_list(list: &PhpValue) -> Vec<i64> {
    let items: Vec<PhpValue> = match list {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        other => to_php_string(other)
            .split(|b| matches!(b, b',' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0c'))
            .filter(|part| !part.is_empty())
            .map(|part| PhpValue::Str(part.to_vec()))
            .collect(),
    };
    let mut out: Vec<i64> = Vec::new();
    for item in items {
        let id = to_php_int(&item).unsigned_abs().min(i64::MAX as u64) as i64;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// `$wpdb->esc_like( $text )`: `addcslashes( $text, '_%\\' )`.
pub fn esc_like(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for b in text {
        if matches!(b, b'_' | b'%' | b'\\') {
            out.push(b'\\');
        }
        out.push(*b);
    }
    out
}

/// `$qv[ $name ]`, or null.
pub(crate) fn var<'a>(qv: &'a PhpValue, name: &str) -> &'a PhpValue {
    match qv {
        PhpValue::Array(items) => items
            .iter()
            .find(|(k, _)| matches!(k, PhpKey::Str(s) if s == name.as_bytes()))
            .map_or(&PhpValue::Null, |(_, v)| v),
        _ => &PhpValue::Null,
    }
}

/// `isset( $qv[ $name ] )`.
pub(crate) fn isset(qv: &PhpValue, name: &str) -> bool {
    !matches!(var(qv, name), PhpValue::Null)
}

/// `$qv[ $name ] = $value`.
pub(crate) fn set_var(qv: &mut PhpValue, name: &str, value: PhpValue) {
    if !matches!(qv, PhpValue::Array(_)) {
        *qv = PhpValue::Array(Vec::new());
    }
    if let PhpValue::Array(items) = qv {
        let key = PhpKey::Str(name.as_bytes().to_vec());
        match items.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => items.push((key, value)),
        }
    }
}

/// PHP's type name in a `TypeError` message.
pub(crate) fn type_name(value: &PhpValue) -> String {
    match value {
        PhpValue::Null => "null".into(),
        PhpValue::Bool(_) => "bool".into(),
        PhpValue::Int(_) => "int".into(),
        PhpValue::Float(_) => "float".into(),
        PhpValue::Str(_) => "string".into(),
        PhpValue::Array(_) => "array".into(),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class.clone(),
        _ => "object".into(),
    }
}

/// The values of an array argument PHP's `array_map()` requires, or its `TypeError`.
pub(crate) fn array_values(value: &PhpValue, function: &str) -> Result<Vec<PhpValue>, UserError> {
    match value {
        PhpValue::Array(items) => Ok(items.iter().map(|(_, v)| v.clone()).collect()),
        other => Err(UserError::Type(format!(
            "{function}(): Argument #2 ($array) must be of type array, {} given",
            type_name(other)
        ))),
    }
}

/// `$array[] = $value`: the next int key is one past the largest int key (0 for none).
pub(crate) fn append(items: &mut Vec<(PhpKey, PhpValue)>, value: PhpValue) {
    let next = items
        .iter()
        .filter_map(|(k, _)| match k {
            PhpKey::Int(i) => Some(*i + 1),
            PhpKey::Str(_) => None,
        })
        .max()
        .unwrap_or(0)
        .max(0);
    items.push((PhpKey::Int(next), value));
}

/// `array_unique( $array )`: the first of each value by string comparison, keys kept.
pub(crate) fn array_unique(items: Vec<(PhpKey, PhpValue)>) -> Vec<(PhpKey, PhpValue)> {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut out = Vec::new();
    for (key, value) in items {
        let text = to_php_string(&value);
        if !seen.contains(&text) {
            seen.push(text);
            out.push((key, value));
        }
    }
    out
}

/// `(array) $value`'s entries.
pub(crate) fn cast_array(value: &PhpValue) -> Vec<(PhpKey, PhpValue)> {
    to_array(value.clone())
}

/// `trim( $text, $chars )` for byte sets.
pub(crate) fn trim_bytes<'a>(text: &'a [u8], chars: &[u8]) -> &'a [u8] {
    let start = text
        .iter()
        .position(|b| !chars.contains(b))
        .unwrap_or(text.len());
    let end = text
        .iter()
        .rposition(|b| !chars.contains(b))
        .map_or(start, |e| e + 1);
    &text[start..end]
}
