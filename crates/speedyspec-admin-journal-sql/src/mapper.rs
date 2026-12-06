//! The Data Mapper between [`StoredEntry`] and a journal row.

use speedyspec_admin_journal_contracts::{
    EntryResult, EntryStatus, JournalEntry, JournalError, StoredEntry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_db_contracts::WpRow;

/// Maps stored entries to and from rows; knows the column names and the JSON of `entry` and `result`.
pub struct EntryMapper;

/// The columns a row is read with, in the order the statements select them.
pub(crate) const COLUMNS: &str =
    "id, user_id, entry, as_of, status, result, received_at, updated_at";

fn store(why: impl std::fmt::Display) -> JournalError {
    JournalError::Store(why.to_string())
}

impl EntryMapper {
    /// The value of the `status` column. The one mapping: `Applying` stays `applying` here, though a result served
    /// to a client calls it `duplicate`.
    pub fn status_column(status: EntryStatus) -> &'static str {
        status.as_str()
    }

    /// The status a `status` column holds.
    pub fn parse_status_column(word: &str) -> Result<EntryStatus, JournalError> {
        EntryStatus::parse(word).ok_or_else(|| store(format!("unknown status column {word:?}")))
    }

    /// The text of the `entry` column.
    pub fn entry_text(entry: &JournalEntry) -> Result<String, JournalError> {
        json_text(&entry.to_value())
    }

    /// The text of the `result` column.
    pub fn result_text(result: &EntryResult) -> Result<String, JournalError> {
        json_text(&result.to_value())
    }

    /// The `method` column: the entry's own method, empty when it takes the route's.
    pub fn method_column(entry: &JournalEntry) -> &'static str {
        entry.params.method.map_or("", |method| method.as_str())
    }

    /// The stored entry a row holds.
    pub fn stored(row: &WpRow) -> Result<StoredEntry, JournalError> {
        let entry = JournalEntry::from_value(&parse_json(&text(row, "entry")?)?)?;
        let result = match optional_text(row, "result")? {
            Some(json) => Some(EntryResult::from_value(&parse_json(&json)?)?),
            None => None,
        };
        Ok(StoredEntry {
            entry,
            user: number(row, "user_id")?,
            as_of_ms: number(row, "as_of")?,
            status: Self::parse_status_column(&text(row, "status")?)?,
            result,
            received_ms: number(row, "received_at")?,
            updated_ms: number(row, "updated_at")?,
        })
    }
}

fn optional_text(row: &WpRow, column: &str) -> Result<Option<String>, JournalError> {
    match row.get(column) {
        Some(Some(bytes)) => String::from_utf8(bytes.clone())
            .map(Some)
            .map_err(|_| store(format!("column {column} is not UTF-8"))),
        Some(None) => Ok(None),
        None => Err(store(format!("column {column} is missing"))),
    }
}

fn text(row: &WpRow, column: &str) -> Result<String, JournalError> {
    optional_text(row, column)?.ok_or_else(|| store(format!("column {column} is null")))
}

fn number<T: std::str::FromStr>(row: &WpRow, column: &str) -> Result<T, JournalError> {
    text(row, column)?
        .trim()
        .parse()
        .map_err(|_| store(format!("column {column} is not a number")))
}

fn parse_json(json: &str) -> Result<Value, JournalError> {
    let parsed: serde_json::Value = serde_json::from_str(json).map_err(store)?;
    Ok(from_json(&parsed))
}

fn from_json(json: &serde_json::Value) -> Value {
    match json {
        serde_json::Value::Null => Value::Null,
        serde_json::Value::Bool(b) => Value::Bool(*b),
        serde_json::Value::Number(n) => n
            .as_i64()
            .map(Value::Int)
            .unwrap_or_else(|| Value::Float(n.as_f64().unwrap_or(0.0))),
        serde_json::Value::String(s) => Value::String(s.clone()),
        serde_json::Value::Array(items) => Value::List(items.iter().map(from_json).collect()),
        serde_json::Value::Object(map) => {
            Value::Map(map.iter().map(|(k, v)| (k.clone(), from_json(v))).collect())
        }
    }
}

/// JSON text of `value`, keeping map order. Lossy on the way back: binary is written as its standard base64 text
/// (padded) and reads back as that `String`, so a route that answers bytes is still recorded; a `DateTime` reads back
/// as a `String`; a non-finite float is written as `null`; and map keys come back sorted.
fn json_text(value: &Value) -> Result<String, JournalError> {
    let mut out = String::new();
    write_json(value, &mut out)?;
    Ok(out)
}

/// Standard base64 (RFC 4648, with `=` padding).
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(ALPHABET[(n >> (18 - 6 * i) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn quote(text: &str, out: &mut String) {
    out.push_str(&serde_json::to_string(text).expect("a string always serializes"));
}

fn write_json(value: &Value, out: &mut String) -> Result<(), JournalError> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => out.push_str(&n.to_string()),
        Value::Float(f) => match serde_json::Number::from_f64(*f) {
            Some(n) => out.push_str(&n.to_string()),
            None => out.push_str("null"),
        },
        Value::String(s) => quote(s, out),
        Value::DateTime(dt) => quote(&dt.to_string(), out),
        Value::Binary(bytes) => quote(&base64(bytes), out),
        Value::List(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(item, out)?;
            }
            out.push(']');
        }
        Value::Map(map) => {
            out.push('{');
            for (i, (key, item)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                quote(key, out);
                out.push(':');
                write_json(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}
