//! The PHP built-ins the query classes call, over [`PhpValue`], with PHP 8's coercions for a non-strict file (no
//! query class declares `strict_types`) and the `TypeError`s PHP raises where it cannot coerce.
//!
//! Each helper is named for the PHP built-in (or WordPress helper) it ports: [`cast`] for the scalar casts and
//! `absint()`, [`sort`] for `sort()` and `array_unique()`, [`strings`] for the string functions (`addcslashes()`
//! as `esc_like()`, `sanitize_key()`, `urldecode()`, `stripslashes()`…) and [`patterns`] for `preg_*` over PCRE2
//! with WordPress's own patterns, [`ksort`] for `ksort()`, [`array`] for the array built-ins `get_posts()` calls
//! (`array_diff()`, `array_splice()`, strict `in_array()`…, with `wp_slash()`, `wp_list_pluck()` and
//! `wp_filter_object_list()`), and [`ids`] for the `absint()` id lists and `wp_parse_id_list()`. The meta, date and
//! `WP_Query` ports share this one copy of each.

pub(crate) mod array;
pub(crate) mod cast;
pub(crate) mod ids;
pub(crate) mod ksort;
pub(crate) mod list;
pub(crate) mod mt;
pub(crate) mod patterns;
pub(crate) mod sort;
pub(crate) mod sprintf;
pub(crate) mod strings;

use speedyspec_php_serialize::semantics::{is_empty, loose_eq, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{ObjectStrings, ObjectValues, QueryError};

/// `zend_zval_value_name()`: how a `TypeError` names the value it was given.
pub(crate) fn value_name(value: &PhpValue) -> String {
    match value {
        PhpValue::Null | PhpValue::Ref(_) | PhpValue::ObjectRef(_) => "null".into(),
        PhpValue::Bool(true) => "true".into(),
        PhpValue::Bool(false) => "false".into(),
        PhpValue::Int(_) => "int".into(),
        PhpValue::Float(_) => "float".into(),
        PhpValue::Str(_) => "string".into(),
        PhpValue::Array(_) => "array".into(),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class.clone(),
    }
}

/// The `TypeError` PHP raises for an internal function's argument: `trim(): Argument #1 ($string) must be of type
/// string, array given`.
pub(crate) fn type_error(
    function: &str,
    position: u8,
    parameter: &str,
    expected: &str,
    value: &PhpValue,
) -> QueryError {
    QueryError::Type(format!(
        "{function}(): Argument #{position} (${parameter}) must be of type {expected}, {} given",
        value_name(value)
    ))
}

/// A `string` parameter of an internal function in a file without `strict_types`: scalars and null coerce as
/// `(string)` does (null with a deprecation PHP only reports), a `Stringable` object is its `__toString()`
/// (through `strings`), and an array or any other object is the function's `TypeError`.
pub(crate) fn string_arg(
    strings: &dyn ObjectStrings,
    function: &str,
    position: u8,
    parameter: &str,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    let error = || type_error(function, position, parameter, "string", value);
    match value {
        PhpValue::Array(_) | PhpValue::Enum { .. } => Err(error()),
        PhpValue::Object { .. } | PhpValue::Custom { .. } => {
            strings.to_string(value)?.ok_or_else(error)
        }
        other => Ok(to_php_string(other)),
    }
}

/// `strtoupper( $string )`: ASCII only, as PHP 8.2+ is.
pub(crate) fn strtoupper(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    Ok(string_arg(strings, "strtoupper", 1, "string", value)?.to_ascii_uppercase())
}

/// `trim( $string )` with its default characters, `" \t\n\r\0\x0B"`.
pub(crate) fn trim(strings: &dyn ObjectStrings, value: &PhpValue) -> Result<Vec<u8>, QueryError> {
    let bytes = string_arg(strings, "trim", 1, "string", value)?;
    let strip = |b: &u8| b" \t\n\r\0\x0B".contains(b);
    let start = bytes.iter().position(|b| !strip(b)).unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !strip(b))
        .map_or(start, |e| e + 1);
    Ok(bytes[start..end].to_vec())
}

/// The PHP built-in `function` of `args` through this crate's port of it, for checking the ports against PHP's own
/// answers (the compat recording's `compat_php` steps): `sort` (the sorted array), `array_unique`, `absint`,
/// `intval`, `int_cast` (`(int)`), `is_scalar`, `empty`, `loose_equal` (`==`), `loose_not_equal` (`!=`) and
/// `preg_replace_cat` (`parse_query()`'s `cat` pattern); phase 3's `ksort` (the sorted array), `array_diff`,
/// `array_intersect`, `array_splice` (`[ $array, $removed ]` of `( $array, $offset, $length, $replacement )`, a null
/// length or replacement passing none), `in_array_strict`, `array_search_strict` (the key, or `false`),
/// `wp_parse_id_list`, `sorted_unique_absints` (`sort( array_map( 'absint', array_unique( (array) $v ) ) )`),
/// `absint_map` (`array_map( 'absint', $v )`), `wp_slash` and `ceil_div` (`max( 0, (int) ceil( $a / $b ) )`); phase
/// 4's `strval_map` (`array_map( 'strval', (array) $v )`, the conditionals' argument), `md5` (lowercase hex), `wp_parse_list`; and `paged_limits` (`'LIMIT ' . absint( ( $page - 1 ) * $ppp ) . ', ' . $ppp`, PHP's `*` included). An
/// object converts through `strings`, as PHP runs its `__toString()`. Not an API: the crate's tests call it.
pub fn call_builtin(
    strings: &dyn ObjectStrings,
    function: &str,
    args: &[PhpValue],
) -> Result<PhpValue, QueryError> {
    let arg = |i: usize| args.get(i).cloned().unwrap_or(PhpValue::Null);
    Ok(match function {
        "sort" => sort::php_sort(strings, &arg(0))?,
        "array_unique" => match arg(0) {
            PhpValue::Array(items) => PhpValue::Array(sort::array_unique(strings, &items)?),
            other => return Err(type_error("array_unique", 1, "array", "array", &other)),
        },
        "absint" => PhpValue::Int(cast::absint(&arg(0))),
        "intval" | "int_cast" => PhpValue::Int(cast::int_cast(&arg(0))),
        "is_scalar" => PhpValue::Bool(cast::is_scalar(&arg(0))),
        "empty" => PhpValue::Bool(is_empty(&arg(0))),
        "loose_equal" => PhpValue::Bool(loose_eq(&arg(0), &arg(1))),
        "loose_not_equal" => PhpValue::Bool(!loose_eq(&arg(0), &arg(1))),
        "preg_replace_cat" => patterns::preg_replace(strings, &patterns::CAT, b"", &arg(0))?,
        "ksort" => {
            let mut items = array_arg("ksort", 1, arg(0))?;
            ksort::ksort(&mut items)?;
            PhpValue::Array(items)
        }
        "array_diff" => PhpValue::Array(array::array_diff(
            strings,
            &array_arg("array_diff", 1, arg(0))?,
            &array_arg("array_diff", 2, arg(1))?,
        )?),
        "array_intersect" => PhpValue::Array(array::array_intersect(
            strings,
            &array_arg("array_intersect", 1, arg(0))?,
            &array_arg("array_intersect", 2, arg(1))?,
        )?),
        "array_splice" => {
            let mut items = array_arg("array_splice", 1, arg(0))?;
            let length = match arg(2) {
                PhpValue::Null => None,
                other => Some(to_php_int(&other)),
            };
            let replacement = match arg(3) {
                PhpValue::Null => Vec::new(),
                other => foreach_values(&crate::PlainObjects, &other)?,
            };
            let removed = array::array_splice(&mut items, to_php_int(&arg(1)), length, replacement);
            list(vec![PhpValue::Array(items), PhpValue::Array(removed)])
        }
        "in_array_strict" => PhpValue::Bool(array::in_array_strict(
            &arg(0),
            &array_arg("in_array", 2, arg(1))?,
        )),
        "array_search_strict" => {
            match array::array_search_strict(&arg(0), &array_arg("array_search", 2, arg(1))?) {
                Some(PhpKey::Int(i)) => PhpValue::Int(i),
                Some(PhpKey::Str(s)) => PhpValue::Str(s),
                None => PhpValue::Bool(false),
            }
        }
        "wp_parse_id_list" => ids::wp_parse_id_list(strings, &arg(0))?,
        "sorted_unique_absints" => {
            ids::sorted_unique_absints(strings, &crate::PlainObjects, arg(0))?
        }
        "absint_map" => ids::absint_map(&arg(0))?,
        "wp_slash" => array::wp_slash(&arg(0)),
        "ceil_div" => PhpValue::Int(array::php_max0(array::ceil_div(
            to_php_int(&arg(0)),
            to_php_int(&arg(1)),
        )?)),
        "strval_map" => PhpValue::Array(crate::conditionals::objects::strvals(
            strings,
            &crate::PlainObjects,
            &arg(0),
        )?),
        "paged_limits" => PhpValue::Str(crate::run::clauses::paged_limits(
            strings,
            to_php_int(&arg(0)),
            &arg(1),
        )?),
        "md5" => PhpValue::Str(md5_hex(&crate::walk::interpolate(strings, &arg(0))?)),
        "wp_parse_list" => PhpValue::Array(list::wp_parse_list(strings, &arg(0))?),
        other => panic!("no port of the PHP built-in {other}"),
    })
}

/// An `array` parameter of an internal function: an array's entries, anything else PHP's `TypeError`.
fn array_arg(
    function: &str,
    position: u8,
    value: PhpValue,
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items),
        other => Err(type_error(function, position, "array", "array", &other)),
    }
}

/// PHP 8.5's `$a == $b`: as [`loose_eq`](speedyspec_php_serialize::semantics::loose_eq) compares two values that
/// are not objects, and with an object on one side as [`sort::spaceship`] compares it, `__toString()` included (a
/// `Stringable` equals a string with its text, a `stdClass` equals `1` and `true`, and no string).
pub(crate) fn loosely_equal(
    strings: &dyn ObjectStrings,
    a: &PhpValue,
    b: &PhpValue,
) -> Result<bool, QueryError> {
    let object = |v: &PhpValue| {
        matches!(
            v,
            PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
        )
    };
    if object(a) != object(b) {
        return Ok(sort::spaceship(strings, a, b)? == std::cmp::Ordering::Equal);
    }
    Ok(speedyspec_php_serialize::semantics::loose_eq(a, b))
}

/// `count( $value )`: an array's length; anything else is a `TypeError` in PHP 8.
pub(crate) fn count(value: &PhpValue) -> Result<usize, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items.len()),
        other => Err(type_error("count", 1, "value", "Countable|array", other)),
    }
}

/// `count( $value )` of what a filter may answer: an array's length, or a live `Countable` object's `count()`
/// through [`ObjectValues::count_of`]; anything else is PHP 8's `TypeError`.
pub(crate) fn count_value(
    objects: &dyn speedyspec_wp_query_contracts::ObjectValues,
    value: &PhpValue,
) -> Result<i64, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items.len() as i64),
        PhpValue::Custom { .. } => match objects.count_of(value)? {
            Some(n) => Ok(n),
            None => Err(type_error("count", 1, "value", "Countable|array", value)),
        },
        other => Err(type_error("count", 1, "value", "Countable|array", other)),
    }
}

/// `$list[] = $value`: an unset (null) list becomes an array, an array gains the next int key; a string is PHP's
/// `[] operator not supported for strings` and any other scalar `Cannot use a scalar value as an array`.
pub(crate) fn append(list: &mut PhpValue, value: PhpValue) -> Result<(), QueryError> {
    let thrown = |message: &str| QueryError::Thrown {
        class: "Error".into(),
        message: message.into(),
    };
    match list {
        PhpValue::Null | PhpValue::Bool(false) => {
            *list = PhpValue::Array(vec![(PhpKey::Int(0), value)]);
            Ok(())
        }
        PhpValue::Array(items) => {
            let next = items
                .iter()
                .filter_map(|(k, _)| match k {
                    PhpKey::Int(i) => Some(*i + 1),
                    PhpKey::Str(_) => None,
                })
                .max()
                .unwrap_or(0);
            items.push((PhpKey::Int(next), value));
            Ok(())
        }
        PhpValue::Str(_) => Err(thrown("[] operator not supported for strings")),
        PhpValue::Object { class, .. } | PhpValue::Custom { class, .. } => Err(thrown(&format!(
            "Cannot use object of type {class} as array"
        ))),
        _ => Err(thrown("Cannot use a scalar value as an array")),
    }
}

/// `implode( $glue, $pieces )` (`$pieces` the second argument, as WordPress passes it): each entry as interpolation
/// converts it; anything but an array is PHP's `TypeError`.
pub(crate) fn implode(
    strings: &dyn ObjectStrings,
    glue: &[u8],
    pieces: &PhpValue,
) -> Result<Vec<u8>, QueryError> {
    let PhpValue::Array(items) = pieces else {
        return Err(type_error("implode", 2, "array", "?array", pieces));
    };
    let mut out = Vec::new();
    for (i, (_, piece)) in items.iter().enumerate() {
        if i > 0 {
            out.extend_from_slice(glue);
        }
        out.extend(crate::walk::interpolate(strings, piece)?);
    }
    Ok(out)
}

/// Whether a property name, as `serialize()` writes it, is a public property: a private (`"\0Class\0name"`) or
/// protected (`"\0*\0name"`) one starts with a NUL byte.
pub(crate) fn is_public(name: &PhpKey) -> bool {
    !matches!(name, PhpKey::Str(s) if s.first() == Some(&0))
}

/// The values `foreach ( $value as $entry )` visits, in order, from `WP_Query`'s methods: an array's entries; an
/// object's public properties (a plain object's, and an enum case's `name`, the one property its value holds); and
/// nothing for anything else (PHP only warns).
///
/// A live object (the PHP binding's marker, [`PhpValue::Custom`]) is walked by PHP, through
/// [`ObjectValues::public_properties`]: its public properties, or what its iterator yields for a `Traversable`.
pub(crate) fn foreach_values(
    objects: &dyn ObjectValues,
    value: &PhpValue,
) -> Result<Vec<PhpValue>, QueryError> {
    Ok(match value {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        PhpValue::Object { properties, .. } => properties
            .iter()
            .filter(|(k, _)| is_public(k))
            .map(|(_, v)| v.clone())
            .collect(),
        PhpValue::Enum { case, .. } => vec![string(case)],
        PhpValue::Custom { .. } => objects
            .public_properties(value)?
            .into_iter()
            .map(|(_, v)| v)
            .collect(),
        _ => Vec::new(),
    })
}

/// The `( $key, $value )` pairs `foreach ( $value as $key => $entry )` visits, as [`foreach_values`] visits the
/// values: an array's entries, an object's public properties, nothing for anything else.
pub(crate) fn foreach_pairs(
    objects: &dyn ObjectValues,
    value: &PhpValue,
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    Ok(match value {
        PhpValue::Array(items) => items.clone(),
        PhpValue::Object { properties, .. } => properties
            .iter()
            .filter(|(k, _)| is_public(k))
            .cloned()
            .collect(),
        PhpValue::Custom { .. } => objects
            .public_properties(value)?
            .into_iter()
            .map(|(k, v)| {
                let key = speedyspec_php_serialize::semantics::to_array_key(&k)
                    .unwrap_or_else(|| PhpKey::Str(Vec::new()));
                (key, v)
            })
            .collect(),
        _ => Vec::new(),
    })
}

/// `reset( $array )`: an array's first entry, `false` for an empty one. PHP 8.5 still takes an object (with a
/// deprecation PHP only reports): its first property whatever its visibility, `false` for none, and an enum case
/// its `name`. Anything else is PHP's `TypeError`.
///
/// A live object (the PHP binding's marker, [`PhpValue::Custom`]) is read by PHP, through
/// [`ObjectValues::first_property`].
pub(crate) fn reset(objects: &dyn ObjectValues, value: &PhpValue) -> Result<PhpValue, QueryError> {
    let first = |items: &[(PhpKey, PhpValue)]| {
        items
            .first()
            .map_or(PhpValue::Bool(false), |(_, v)| v.clone())
    };
    match value {
        PhpValue::Array(items)
        | PhpValue::Object {
            properties: items, ..
        } => Ok(first(items)),
        PhpValue::Enum { case, .. } => Ok(string(case)),
        PhpValue::Custom { .. } => objects.first_property(value),
        other => Err(type_error("reset", 1, "array", "array", other)),
    }
}

/// `(array) $value`: PHP's cast, a live object's through [`ObjectValues::array_cast`] (only PHP holds its property
/// table), every other value as `speedyspec_php_serialize::semantics::to_array` casts it.
pub(crate) fn to_array(
    objects: &dyn ObjectValues,
    value: PhpValue,
) -> Result<Vec<(PhpKey, PhpValue)>, QueryError> {
    match value {
        PhpValue::Custom { .. } => match objects.array_cast(&value)? {
            PhpValue::Array(items) => Ok(items),
            _ => Ok(Vec::new()),
        },
        other => Ok(speedyspec_php_serialize::semantics::to_array(other)),
    }
}

/// `array_key_first( $array )`: an array's first key (`None`, PHP's null, for an empty one); anything else is PHP's
/// `TypeError`.
pub(crate) fn array_key_first(value: &PhpValue) -> Result<Option<PhpKey>, QueryError> {
    match value {
        PhpValue::Array(items) => Ok(items.first().map(|(k, _)| k.clone())),
        other => Err(type_error("array_key_first", 1, "array", "array", other)),
    }
}

/// `preg_split( '/[,\s]+/', $subject )` with the subject as PHP reads a `string` parameter: the pieces between the
/// runs of commas and white space, the empty ones at either end kept, as a list.
pub(crate) fn split_list(
    strings: &dyn ObjectStrings,
    value: &PhpValue,
) -> Result<PhpValue, QueryError> {
    let subject = string_arg(strings, "preg_split", 2, "subject", value)?;
    patterns::LIST.split(&subject)
}

/// `preg_replace( '/\W/', '_', $subject )`: every byte but `[A-Za-z0-9_]` becomes `_` (no `u` flag, C locale).
pub(crate) fn non_word_to_underscore(subject: &[u8]) -> Vec<u8> {
    subject
        .iter()
        .map(|&b| {
            if b.is_ascii_alphanumeric() || b == b'_' {
                b
            } else {
                b'_'
            }
        })
        .collect()
}

/// PHP's truth of a value: the opposite of `empty()`.
pub(crate) fn truthy(value: &PhpValue) -> bool {
    !is_empty(value)
}

/// A PHP list: `array( $a, $b, … )`.
pub(crate) fn list(values: Vec<PhpValue>) -> PhpValue {
    PhpValue::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (PhpKey::Int(i as i64), v))
            .collect(),
    )
}

/// A string key.
pub(crate) fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

/// A string value.
pub(crate) fn string(text: impl AsRef<[u8]>) -> PhpValue {
    PhpValue::Str(text.as_ref().to_vec())
}

/// PHP's `===`: same type and value; arrays with the same pairs in the same order. Floats compare numerically
/// (`NAN !== NAN`, `0.0 === -0.0`), unlike [`PhpValue`]'s bitwise `==`.
pub(crate) fn identical(a: &PhpValue, b: &PhpValue) -> bool {
    match (a, b) {
        (PhpValue::Float(x), PhpValue::Float(y)) => x == y,
        (PhpValue::Array(x), PhpValue::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && identical(vx, vy))
        }
        _ => a == b,
    }
}

/// A number as PHP 8 reads one: an `int`, or a `float` for a fraction, an exponent or an integer out of range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    /// The number as a float.
    pub(crate) fn as_f64(self) -> f64 {
        match self {
            Number::Int(i) => i as f64,
            Number::Float(f) => f,
        }
    }

    /// `$a >= $b` between two numbers: ints compare exactly, anything with a float as floats (NaN is never `>=`).
    pub(crate) fn ge(self, other: Number) -> bool {
        match (self, other) {
            (Number::Int(a), Number::Int(b)) => a >= b,
            (a, b) => a.as_f64() >= b.as_f64(),
        }
    }

    /// `$a <= $b`, as [`Number::ge`].
    pub(crate) fn le(self, other: Number) -> bool {
        match (self, other) {
            (Number::Int(a), Number::Int(b)) => a <= b,
            (a, b) => a.as_f64() <= b.as_f64(),
        }
    }
}

/// PHP's white space around a numeric string: space, `\t`, `\n`, `\r`, `\v` and `\f`.
fn numeric_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

/// The length of the longest number at the start of `bytes` (a sign, digits with an optional fraction, an optional
/// exponent), and whether it is an integer; `None` when no digit starts it.
fn number_prefix(bytes: &[u8]) -> Option<(usize, bool)> {
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let whole = digits(i);
    i += whole;
    let mut integer = true;
    let mut fraction = 0;
    if bytes.get(i) == Some(&b'.') {
        fraction = digits(i + 1);
        if whole + fraction > 0 {
            integer = false;
            i += 1 + fraction;
        }
    }
    if whole + fraction == 0 {
        return None;
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(i + 1), Some(b'+' | b'-')));
        let exponent = digits(i + 1 + sign);
        if exponent > 0 {
            integer = false;
            i += 1 + sign + exponent;
        }
    }
    Some((i, integer))
}

/// The number a prefix reads as: an integer that fits is an `int`, anything else a `float`.
fn read_number(text: &[u8], integer: bool) -> Number {
    let text = std::str::from_utf8(text).expect("a number prefix is ASCII");
    if integer && let Ok(i) = text.parse::<i64>() {
        return Number::Int(i);
    }
    Number::Float(text.parse::<f64>().unwrap_or(0.0))
}

/// `is_numeric()` of a string (PHP 8): optional leading and trailing white space around a decimal number, with an
/// optional sign, fraction and exponent. Hexadecimal and empty strings are not numeric.
pub(crate) fn numeric_string(bytes: &[u8]) -> Option<Number> {
    let start = bytes.iter().position(|&b| !numeric_space(b))?;
    let end = bytes.iter().rposition(|&b| !numeric_space(b))? + 1;
    let body = &bytes[start..end];
    match number_prefix(body) {
        Some((len, integer)) if len == body.len() => Some(read_number(body, integer)),
        _ => None,
    }
}

/// `is_numeric( $value )` with the number it reads as: ints and floats (NaN and the infinities included) and
/// numeric strings; never booleans, null, arrays or objects.
pub(crate) fn number(value: &PhpValue) -> Option<Number> {
    match value {
        PhpValue::Int(i) => Some(Number::Int(*i)),
        PhpValue::Float(f) => Some(Number::Float(*f)),
        PhpValue::Str(s) => numeric_string(s),
        _ => None,
    }
}

/// `is_numeric( $value )`.
pub(crate) fn is_numeric(value: &PhpValue) -> bool {
    number(value).is_some()
}

/// The number at the start of a string that is not numeric as a whole (`"5abc"` is 5, PHP warning "A non-numeric
/// value encountered"), after leading white space; `None` when no digit starts it (`"abc"`, `""`).
fn leading_number(bytes: &[u8]) -> Option<Number> {
    let start = bytes.iter().position(|&b| !numeric_space(b))?;
    let body = &bytes[start..];
    number_prefix(body).map(|(len, integer)| read_number(&body[..len], integer))
}

/// `$a * $b` of an int and any value, as PHP 8.5's `*` computes it at run time: an int result that overflows is a
/// float; null and the booleans are 0 and 1; a numeric string is its number, and a string that only starts with
/// one its leading number (PHP warns); a string with no leading number, an array or an object is PHP's
/// `TypeError`, `Unsupported operand types: int * string`.
pub(crate) fn multiply_int(a: i64, b: &PhpValue) -> Result<PhpValue, QueryError> {
    let unsupported = || {
        QueryError::Type(format!(
            "Unsupported operand types: int * {}",
            value_name(b)
        ))
    };
    let n = match b {
        PhpValue::Null => Number::Int(0),
        PhpValue::Bool(x) => Number::Int(i64::from(*x)),
        PhpValue::Int(i) => Number::Int(*i),
        PhpValue::Float(f) => Number::Float(*f),
        PhpValue::Str(s) => numeric_string(s)
            .or_else(|| leading_number(s))
            .ok_or_else(unsupported)?,
        _ => return Err(unsupported()),
    };
    Ok(match n {
        Number::Int(i) => a
            .checked_mul(i)
            .map_or(PhpValue::Float(a as f64 * i as f64), PhpValue::Int),
        Number::Float(f) => PhpValue::Float(a as f64 * f),
    })
}

/// `$value + 1`, as PHP 8.5 computes it (`have_posts()`'s `$this->current_post + 1`, L3872): an int that overflows is
/// a float; null and the booleans are 0 and 1; a numeric string is its number, and a string that only starts with one
/// its leading number (PHP warns); a string with no leading number, an array or an object is PHP's `TypeError`,
/// `Unsupported operand types: string + int`.
pub(crate) fn plus_one(value: &PhpValue) -> Result<PhpValue, QueryError> {
    let unsupported = || {
        QueryError::Type(format!(
            "Unsupported operand types: {} + int",
            value_name(value)
        ))
    };
    let n = match value {
        PhpValue::Null => Number::Int(0),
        PhpValue::Bool(x) => Number::Int(i64::from(*x)),
        PhpValue::Int(i) => Number::Int(*i),
        PhpValue::Float(f) => Number::Float(*f),
        PhpValue::Str(s) => numeric_string(s)
            .or_else(|| leading_number(s))
            .ok_or_else(unsupported)?,
        _ => return Err(unsupported()),
    };
    Ok(match n {
        Number::Int(i) => i
            .checked_add(1)
            .map_or(PhpValue::Float(i as f64 + 1.0), PhpValue::Int),
        Number::Float(f) => PhpValue::Float(f + 1.0),
    })
}

/// `++$value`, as PHP 8.5 increments it (`next_post()`'s `++$this->current_post`, L3776): an int that overflows is a
/// float, a float gains 1, null becomes 1, and a boolean stays as it is; a numeric string (white space allowed) is its
/// number plus 1; any other string is incremented as Perl does (`'a'` to `'b'`, `'Az'` to `'Ba'`, `'zz'` to `'aaa'`,
/// `''` to `'1'`; PHP deprecates it); an array or object is PHP's `TypeError`, `Cannot increment array`.
pub(crate) fn increment(value: &PhpValue) -> Result<PhpValue, QueryError> {
    match value {
        PhpValue::Null => Ok(PhpValue::Int(1)),
        PhpValue::Bool(_) => Ok(value.clone()),
        PhpValue::Int(_) | PhpValue::Float(_) => plus_one(value),
        PhpValue::Str(s) => match numeric_string(s) {
            Some(_) => plus_one(value),
            None => Ok(PhpValue::Str(string_increment(s))),
        },
        other => Err(QueryError::Type(format!(
            "Cannot increment {}",
            value_name(other)
        ))),
    }
}

/// `str_increment()`'s rules as `++` applies them to a string that is not numeric: from the last byte, `z`, `Z` and
/// `9` wrap and carry; a byte that is not alphanumeric stops the carry; a carry past the first byte prepends `a`, `A`
/// or `1`. An empty string becomes `'1'`.
fn string_increment(bytes: &[u8]) -> Vec<u8> {
    if bytes.is_empty() {
        return b"1".to_vec();
    }
    let mut out = bytes.to_vec();
    let mut i = out.len();
    while i > 0 {
        i -= 1;
        let (next, carry) = match out[i] {
            b'z' => (b'a', true),
            b'Z' => (b'A', true),
            b'9' => (b'0', true),
            c if c.is_ascii_alphanumeric() => (c + 1, false),
            _ => return out,
        };
        out[i] = next;
        if !carry {
            return out;
        }
        if i == 0 {
            let lead = match next {
                b'a' => b'a',
                b'A' => b'A',
                _ => b'1',
            };
            out.insert(0, lead);
        }
    }
    out
}

/// `(float) $value`: a string reads its leading number after white space (`"5.5abc"` is 5.5, `"abc"` 0), null and
/// false 0, true 1, an array 0 when empty and 1 otherwise, an object 1.
pub(crate) fn to_float(value: &PhpValue) -> f64 {
    match value {
        PhpValue::Float(f) => *f,
        PhpValue::Str(s) => {
            let start = s.iter().position(|&b| !numeric_space(b)).unwrap_or(s.len());
            let body = &s[start..];
            number_prefix(body).map_or(0.0, |(len, _)| {
                std::str::from_utf8(&body[..len])
                    .ok()
                    .and_then(|t| t.parse::<f64>().ok())
                    .unwrap_or(0.0)
            })
        }
        other => to_php_int(other) as f64,
    }
}

/// A `?int` parameter of an internal function (PHP 8.5, non-strict): null stays null, booleans are 0 and 1, a
/// float or numeric string that fits truncates toward zero (PHP only deprecates the lost fraction), and anything
/// else is a `TypeError`: `mktime(): Argument #6 ($year) must be of type ?int, string given`.
pub(crate) fn nullable_int_arg(
    function: &str,
    position: u8,
    parameter: &str,
    value: &PhpValue,
) -> Result<Option<i64>, QueryError> {
    let fits = |f: f64| {
        f.is_finite() && (-9.223_372_036_854_776e18..9.223_372_036_854_776e18).contains(&f)
    };
    let error = || type_error(function, position, parameter, "?int", value);
    match value {
        PhpValue::Null => Ok(None),
        PhpValue::Bool(b) => Ok(Some(i64::from(*b))),
        PhpValue::Int(i) => Ok(Some(*i)),
        PhpValue::Float(f) if fits(*f) => Ok(Some(f.trunc() as i64)),
        PhpValue::Str(s) => match numeric_string(s) {
            Some(Number::Int(i)) => Ok(Some(i)),
            Some(Number::Float(f)) if fits(f) => Ok(Some(f.trunc() as i64)),
            _ => Err(error()),
        },
        _ => Err(error()),
    }
}

/// `sprintf( '%02d', $value )`: the value as `(int)` reads it, zero-padded to two characters (the sign counts).
pub(crate) fn two_digits(value: &PhpValue) -> String {
    format!("{:02}", to_php_int(value))
}

/// `md5( $text )` as lowercase hex, bytes.
pub(crate) fn md5_hex(text: &[u8]) -> Vec<u8> {
    use md5::{Digest, Md5};
    Md5::digest(text)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::neutral::PlainObjects;

    #[test]
    fn plus_one_and_increment_follow_php_8_5() {
        let s = |t: &str| PhpValue::Str(t.as_bytes().to_vec());
        for (value, plus, incremented) in [
            (PhpValue::Null, Ok(PhpValue::Int(1)), Ok(PhpValue::Int(1))),
            (
                PhpValue::Bool(true),
                Ok(PhpValue::Int(2)),
                Ok(PhpValue::Bool(true)),
            ),
            (s("2"), Ok(PhpValue::Int(3)), Ok(PhpValue::Int(3))),
            (s(" 3"), Ok(PhpValue::Int(4)), Ok(PhpValue::Int(4))),
            (s("3abc"), Ok(PhpValue::Int(4)), Ok(s("3abd"))),
            (
                s("1e2"),
                Ok(PhpValue::Float(101.0)),
                Ok(PhpValue::Float(101.0)),
            ),
            (
                s("abc"),
                Err("Unsupported operand types: string + int"),
                Ok(s("abd")),
            ),
            (
                s(""),
                Err("Unsupported operand types: string + int"),
                Ok(s("1")),
            ),
            (
                PhpValue::Int(i64::MAX),
                Ok(PhpValue::Float(9.223_372_036_854_776e18)),
                Ok(PhpValue::Float(9.223_372_036_854_776e18)),
            ),
            (
                PhpValue::Array(vec![]),
                Err("Unsupported operand types: array + int"),
                Err("Cannot increment array"),
            ),
        ] {
            let message = |r: Result<PhpValue, QueryError>| {
                r.map_err(|e| match e {
                    QueryError::Type(m) => m,
                    other => panic!("{other:?}"),
                })
            };
            assert_eq!(
                message(plus_one(&value)),
                plus.map_err(str::to_owned),
                "{value:?} + 1"
            );
            assert_eq!(
                message(increment(&value)),
                incremented.map_err(str::to_owned),
                "++{value:?}"
            );
        }
        for (from, to) in [
            ("Az", "Ba"),
            ("zz", "aaa"),
            ("Zz", "AAa"),
            ("a9", "b0"),
            ("9z", "10a"),
            ("-", "-"),
            ("a-z", "a-a"),
        ] {
            assert_eq!(
                string_increment(from.as_bytes()),
                to.as_bytes(),
                "++'{from}'"
            );
        }
    }

    #[test]
    fn numeric_strings_read_as_php_8_reads_them() {
        for (text, expected) in [
            (" 5", Some(Number::Int(5))),
            ("5 ", Some(Number::Int(5))),
            ("\n5\n", Some(Number::Int(5))),
            ("+5", Some(Number::Int(5))),
            ("5.", Some(Number::Float(5.0))),
            (".5", Some(Number::Float(0.5))),
            ("1e3", Some(Number::Float(1000.0))),
            ("99999999999999999999", Some(Number::Float(1e20))),
            ("0x1A", None),
            ("", None),
            (" ", None),
            (".", None),
            ("1e", None),
            ("3abc", None),
        ] {
            assert_eq!(numeric_string(text.as_bytes()), expected, "{text:?}");
        }
        for (text, expected) in [
            (" 5.5abc", 5.5),
            ("abc", 0.0),
            ("1e2x", 100.0),
            ("  -.5e1", -5.0),
        ] {
            assert_eq!(to_float(&string(text)), expected, "{text:?}");
        }
    }

    #[test]
    fn int_parameters_coerce_as_php_does() {
        let year = |v: PhpValue| nullable_int_arg("mktime", 6, "year", &v);
        assert_eq!(year(PhpValue::Null).unwrap(), None);
        assert_eq!(year(string(" 2026")).unwrap(), Some(2026));
        assert_eq!(year(string("2026.5")).unwrap(), Some(2026));
        assert_eq!(year(PhpValue::Float(2026.7)).unwrap(), Some(2026));
        assert_eq!(year(PhpValue::Bool(true)).unwrap(), Some(1));
        for (value, given) in [
            (string("2026abc"), "string"),
            (PhpValue::Float(1e30), "float"),
            (PhpValue::Float(f64::NAN), "float"),
            (list(vec![PhpValue::Int(1)]), "array"),
        ] {
            match year(value) {
                Err(QueryError::Type(m)) => assert_eq!(
                    m,
                    format!("mktime(): Argument #6 ($year) must be of type ?int, {given} given")
                ),
                other => panic!("{other:?}"),
            }
        }
        assert_eq!(two_digits(&PhpValue::Int(-5)), "-5");
        assert_eq!(two_digits(&string("x")), "00");
        assert_eq!(two_digits(&PhpValue::Float(45.9)), "45");
    }

    /// An object with `properties` in order, named as `serialize()` names them.
    fn object(class: &str, properties: Vec<(&[u8], PhpValue)>) -> PhpValue {
        PhpValue::Object {
            class: class.into(),
            properties: properties
                .into_iter()
                .map(|(k, v)| (PhpKey::Str(k.to_vec()), v))
                .collect(),
        }
    }

    /// `class A { private $p = 'priv'; protected $q = 'prot'; public $r = 'pub'; }`.
    fn mixed_visibility() -> PhpValue {
        object(
            "A",
            vec![
                (b"\0A\0p", string("priv")),
                (b"\0*\0q", string("prot")),
                (b"r", string("pub")),
            ],
        )
    }

    /// The static PHP 8.5.12 CLI's answers: `reset()` of an object is deprecated, not an error, and answers its first
    /// property of any visibility (`priv` for [`mixed_visibility`]), `false` for none, an enum case its `name`;
    /// a string, null or int is the `TypeError`. `array_key_first()` of a string is its `TypeError` too.
    #[test]
    fn reset_takes_an_object_as_php_8_5_does() {
        assert_eq!(
            reset(&PlainObjects, &mixed_visibility()).unwrap(),
            string("priv")
        );
        assert_eq!(
            reset(
                &PlainObjects,
                &object("B", vec![(b"x", string("one")), (b"y", string("two"))])
            )
            .unwrap(),
            string("one")
        );
        assert_eq!(
            reset(&PlainObjects, &object("stdClass", vec![])).unwrap(),
            PhpValue::Bool(false)
        );
        let case = PhpValue::Enum {
            class: "E".into(),
            case: "A".into(),
        };
        assert_eq!(reset(&PlainObjects, &case).unwrap(), string("A"));
        assert_eq!(
            reset(&PlainObjects, &list(vec![string("x"), string("y")])).unwrap(),
            string("x")
        );
        assert_eq!(
            reset(&PlainObjects, &list(vec![])).unwrap(),
            PhpValue::Bool(false)
        );
        for (value, given) in [
            (string("str"), "string"),
            (PhpValue::Null, "null"),
            (PhpValue::Int(5), "int"),
        ] {
            match reset(&PlainObjects, &value) {
                Err(QueryError::Type(m)) => assert_eq!(
                    m,
                    format!("reset(): Argument #1 ($array) must be of type array, {given} given")
                ),
                other => panic!("{other:?}"),
            }
        }
        match array_key_first(&string("x")) {
            Err(QueryError::Type(m)) => assert_eq!(
                m,
                "array_key_first(): Argument #1 ($array) must be of type array, string given"
            ),
            other => panic!("{other:?}"),
        }
        let keyed = PhpValue::Array(vec![
            (PhpKey::Int(3), string("x")),
            (PhpKey::Int(1), string("y")),
        ]);
        assert_eq!(array_key_first(&keyed).unwrap(), Some(PhpKey::Int(3)));
        assert_eq!(array_key_first(&list(vec![])).unwrap(), None);
    }

    /// The static PHP 8.5.12 CLI's answers: `foreach` over an object outside its class visits its public properties
    /// in order (`pub` for [`mixed_visibility`]); over an enum case its `name`; over a string or null nothing (PHP
    /// warns).
    #[test]
    fn foreach_visits_public_properties_as_php_does() {
        let walk = |value: &PhpValue| foreach_values(&PlainObjects, value).unwrap();
        assert_eq!(walk(&mixed_visibility()), vec![string("pub")]);
        assert_eq!(
            walk(&object(
                "stdClass",
                vec![(b"a", PhpValue::Int(1)), (b"b", PhpValue::Int(2))]
            )),
            vec![PhpValue::Int(1), PhpValue::Int(2)]
        );
        let case = PhpValue::Enum {
            class: "U".into(),
            case: "X".into(),
        };
        assert_eq!(walk(&case), vec![string("X")]);
        assert_eq!(walk(&string("abc")), Vec::<PhpValue>::new());
        assert_eq!(walk(&PhpValue::Null), Vec::<PhpValue>::new());
    }

    /// A live object's table, as the PHP adapter answers it: [`mixed_visibility`] behind a marker.
    struct LiveObjects;

    impl LiveObjects {
        fn marker() -> PhpValue {
            PhpValue::Custom {
                class: "A".into(),
                data: b"\0live:1".to_vec(),
            }
        }
    }

    impl ObjectValues for LiveObjects {
        fn property(&self, _: &PhpValue, _: &[u8]) -> Result<Option<PhpValue>, QueryError> {
            Ok(None)
        }
        fn instance_of(&self, _: &PhpValue, _: &str) -> bool {
            false
        }
        fn serialize(&self, _: &PhpValue) -> Result<Vec<u8>, QueryError> {
            Ok(Vec::new())
        }
        fn public_properties(
            &self,
            value: &PhpValue,
        ) -> Result<Vec<(PhpValue, PhpValue)>, QueryError> {
            assert_eq!(*value, Self::marker());
            Ok(vec![(string("r"), string("pub"))])
        }
        fn first_property(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
            assert_eq!(*value, Self::marker());
            Ok(string("priv"))
        }
        fn array_cast(&self, value: &PhpValue) -> Result<PhpValue, QueryError> {
            assert_eq!(*value, Self::marker());
            Ok(PhpValue::Array(vec![
                (PhpKey::Str(b"\0A\0p".to_vec()), string("priv")),
                (PhpKey::Int(5), string("five")),
            ]))
        }
    }

    /// `(array)` of a live object is the port's (PHP's cast, mangled names and int keys included); a port written
    /// before `array_cast()` casts it to `array()`. Every other value is cast in Rust.
    #[test]
    fn live_objects_are_cast_by_the_port() {
        let live = LiveObjects::marker();
        assert_eq!(
            to_array(&LiveObjects, live.clone()).unwrap(),
            vec![
                (PhpKey::Str(b"\0A\0p".to_vec()), string("priv")),
                (PhpKey::Int(5), string("five")),
            ]
        );
        assert!(to_array(&PlainObjects, live).unwrap().is_empty());
        assert_eq!(
            to_array(&PlainObjects, string("x")).unwrap(),
            vec![(PhpKey::Int(0), string("x"))]
        );
    }

    /// A live object is walked and reset by the port, as PHP walks it: `foreach` visits its public properties and
    /// `reset()` answers its first property whatever its visibility. Ports written before the two methods answer
    /// their neutral `foreach` of nothing and `reset()` of `false`.
    #[test]
    fn live_objects_are_walked_by_the_port() {
        let live = LiveObjects::marker();
        assert_eq!(
            foreach_values(&LiveObjects, &live).unwrap(),
            vec![string("pub")]
        );
        assert_eq!(reset(&LiveObjects, &live).unwrap(), string("priv"));
        assert_eq!(
            foreach_values(&PlainObjects, &live).unwrap(),
            Vec::<PhpValue>::new()
        );
        assert_eq!(reset(&PlainObjects, &live).unwrap(), PhpValue::Bool(false));
    }
}
