//! `wpdb::_escape()`'s rules with no connection, for tests and for Rust callers with no database.

use speedyspec_hooks::Value;
use speedyspec_wp_text_contracts::{Database, TextError};

/// Escapes as `wpdb::_escape()` does over a `utf8mb4` connection: arrays value by value (keys kept, nested arrays
/// recursively), scalars through `mysqli_real_escape_string()`'s rules, anything else `""`, then each `%` replaced by
/// the placeholder escape, as `add_placeholder_escape()` does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryDatabase {
    placeholder_escape: Vec<u8>,
}

impl MemoryDatabase {
    /// An adapter whose `wpdb::placeholder_escape()` is `placeholder_escape` (WordPress makes it `{` + a hash +
    /// `}`, fixed for the request).
    ///
    /// @param placeholder_escape
    ///     What each `%` becomes.
    /// @return
    ///     The adapter.
    pub fn new(placeholder_escape: impl Into<Vec<u8>>) -> MemoryDatabase {
        MemoryDatabase {
            placeholder_escape: placeholder_escape.into(),
        }
    }

    /// `wpdb::_real_escape( $data )`.
    fn real_escape(&self, data: &Value) -> Value {
        let Some(text) = scalar_string(data) else {
            return Value::Str(String::new());
        };
        let mut out = Vec::with_capacity(text.len() + 8);
        for &byte in &text {
            match byte {
                0 => out.extend_from_slice(b"\\0"),
                b'\n' => out.extend_from_slice(b"\\n"),
                b'\r' => out.extend_from_slice(b"\\r"),
                b'\\' | b'\'' | b'"' => out.extend_from_slice(&[b'\\', byte]),
                0x1a => out.extend_from_slice(b"\\Z"),
                b'%' => out.extend_from_slice(&self.placeholder_escape),
                _ => out.push(byte),
            }
        }
        match String::from_utf8(out) {
            Ok(s) => Value::Str(s),
            Err(e) => Value::Bytes(e.into_bytes()),
        }
    }
}

impl Database for MemoryDatabase {
    fn escape(&self, data: &Value) -> Result<Value, TextError> {
        Ok(match &*data.read() {
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|(key, value)| {
                        let value = value.read();
                        let escaped = match &*value {
                            Value::Array(_) => self.escape(&value)?,
                            other => self.real_escape(other),
                        };
                        Ok((key.clone(), escaped))
                    })
                    .collect::<Result<_, TextError>>()?,
            ),
            other => self.real_escape(other),
        })
    }
}

/// A scalar as PHP's string conversion makes it; `None` for what `is_scalar()` rejects.
fn scalar_string(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::Str(s) => Some(s.as_bytes().to_vec()),
        Value::Bytes(b) => Some(b.clone()),
        Value::Int(n) => Some(n.to_string().into_bytes()),
        Value::Bool(true) => Some(b"1".to_vec()),
        Value::Bool(false) => Some(Vec::new()),
        Value::Float(f) => Some(php_float(*f).into_bytes()),
        Value::Null | Value::Array(_) | Value::Opaque(_) => None,
    }
}

/// A float as PHP 8 prints it (`serialize_precision` -1): the shortest round-trip digits, in exponent form below
/// 1e-4 or from 1e15.
fn php_float(f: f64) -> String {
    if f.is_nan() {
        return "NAN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "INF" } else { "-INF" }.into();
    }
    let magnitude = f.abs();
    if magnitude != 0.0 && !(1e-4..1e15).contains(&magnitude) {
        let formatted = format!("{f:e}");
        let (mantissa, exponent) = formatted.split_once('e').unwrap_or((&formatted, "0"));
        let mantissa = if mantissa.contains('.') {
            mantissa.to_string()
        } else {
            format!("{mantissa}.0")
        };
        let exponent: i32 = exponent.parse().unwrap_or(0);
        return format!("{mantissa}E{exponent:+}");
    }
    if f == f.trunc() {
        return format!("{f:.0}");
    }
    format!("{f}")
}

#[cfg(test)]
mod tests {
    use super::php_float;

    #[test]
    fn floats_print_as_php_does() {
        assert_eq!(php_float(1.5), "1.5");
        assert_eq!(php_float(2.0), "2");
        assert_eq!(php_float(-3.0), "-3");
        assert_eq!(php_float(0.1), "0.1");
        assert_eq!(php_float(1e25), "1.0E+25");
        assert_eq!(php_float(1.5e-7), "1.5E-7");
        assert_eq!(php_float(0.0), "0");
        assert_eq!(php_float(-0.0), "-0");
    }
}
