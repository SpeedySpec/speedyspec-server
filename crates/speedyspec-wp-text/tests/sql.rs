//! `esc_sql()` over the `Database` port, with the memory adapter's `wpdb::_escape()` rules.

use std::rc::Rc;

use speedyspec_hooks::{Key, Value};
use speedyspec_wp_text::SqlEscaping;
use speedyspec_wp_text_memory::MemoryDatabase;

fn esc_sql(data: Value) -> Value {
    SqlEscaping::new(Rc::new(MemoryDatabase::new("{ph}")))
        .esc_sql(&data)
        .unwrap()
}

fn text(value: &Value) -> Vec<u8> {
    match value {
        Value::Str(s) => s.as_bytes().to_vec(),
        Value::Bytes(b) => b.clone(),
        other => panic!("a string, not {}", kind(other)),
    }
}

fn kind(value: &Value) -> &'static str {
    match value {
        Value::Array(_) => "an array",
        Value::Null => "null",
        _ => "something else",
    }
}

#[test]
fn a_string_is_escaped_as_mysqli_real_escape_string_does() {
    let out = esc_sql(Value::Bytes(b"it's \"a\"\0\n\r\\\x1a".to_vec()));
    assert_eq!(text(&out), b"it\\'s \\\"a\\\"\\0\\n\\r\\\\\\Z");
}

#[test]
fn a_percent_becomes_the_placeholder_escape() {
    assert_eq!(text(&esc_sql(Value::Str("50% off".into()))), b"50{ph} off");
}

#[test]
fn scalars_are_strings_and_the_rest_empty() {
    assert_eq!(text(&esc_sql(Value::Int(42))), b"42");
    assert_eq!(text(&esc_sql(Value::Float(1.5))), b"1.5");
    assert_eq!(text(&esc_sql(Value::Bool(true))), b"1");
    assert_eq!(text(&esc_sql(Value::Bool(false))), b"");
    assert_eq!(text(&esc_sql(Value::Null)), b"");
}

#[test]
fn an_array_is_escaped_value_by_value_keeping_keys() {
    let data = Value::Array(vec![
        (Key::Str("a".into()), Value::Str("o'k".into())),
        (
            Key::Int(7),
            Value::Array(vec![(Key::Int(0), Value::Str("x\ny".into()))]),
        ),
        (Key::Int(8), Value::Null),
    ]);
    let Value::Array(items) = esc_sql(data) else {
        panic!("an array")
    };
    assert_eq!(items.len(), 3);
    assert!(matches!(&items[0].0, Key::Str(k) if k == "a"));
    assert_eq!(text(&items[0].1), b"o\\'k");
    assert!(matches!(items[1].0, Key::Int(7)));
    let Value::Array(inner) = &items[1].1 else {
        panic!("a nested array")
    };
    assert_eq!(text(&inner[0].1), b"x\\ny");
    assert_eq!(text(&items[2].1), b"");
}
