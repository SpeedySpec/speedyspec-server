//! `PhpObjectValues::serialize()` of plain values, made in Rust (it feeds `query_vars_hash`), against PHP 8.5's own
//! `serialize()` of the same values: 600 seeded cases written by tests/fixtures/serialize.php under the PHP CLI,
//! with numeric-string keys (PHP's `"5"` is `i:5;`), negative and leading-zero strings, keys given twice, nested
//! arrays, bools, null, ints and bytes >= 0x80. No PHP runs here: a plain value never reaches PHP.

use std::path::PathBuf;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::ObjectValues;
use speedyspec_wp_query_php::PhpObjectValues;

fn hex(value: &serde_json::Value) -> Vec<u8> {
    let text = value["hex"].as_str().expect("hex text");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex"))
        .collect()
}

/// A fixture key: an int as a JSON number, a string as `{"hex": …}`, as given before PHP built the array.
fn key(value: &serde_json::Value) -> PhpKey {
    match value.as_i64() {
        Some(i) => PhpKey::Int(i),
        None => PhpKey::Str(hex(value)),
    }
}

/// A fixture value (tests/fixtures/serialize.php's encoding).
fn value(value: &serde_json::Value) -> PhpValue {
    match value {
        serde_json::Value::Null => PhpValue::Null,
        serde_json::Value::Bool(b) => PhpValue::Bool(*b),
        serde_json::Value::Number(n) => PhpValue::Int(n.as_i64().expect("an int")),
        serde_json::Value::Object(map) if map.contains_key("hex") => PhpValue::Str(hex(value)),
        serde_json::Value::Object(map) => PhpValue::Array(
            map["array"]
                .as_array()
                .expect("an array's entries")
                .iter()
                .map(|pair| (key(&pair[0]), self::value(&pair[1])))
                .collect(),
        ),
        other => panic!("not a fixture value: {other}"),
    }
}

/// Whether `value` holds an array entry whose given key PHP makes an int, or a key given twice.
fn normalized_keys(value: &PhpValue) -> (bool, bool) {
    let PhpValue::Array(items) = value else {
        return (false, false);
    };
    let mut numeric = items.iter().any(|(k, _)| {
        matches!(k, PhpKey::Str(s) if speedyspec_php_serialize::semantics::is_integer_key(s))
    });
    let mut twice = (1..items.len()).any(|i| {
        let as_php = |k: &PhpKey| match k {
            PhpKey::Str(s) if speedyspec_php_serialize::semantics::is_integer_key(s) => {
                PhpKey::Int(std::str::from_utf8(s).unwrap().parse().unwrap())
            }
            k => k.clone(),
        };
        items[..i]
            .iter()
            .any(|(k, _)| as_php(k) == as_php(&items[i].0))
    });
    for (_, v) in items {
        let (n, t) = normalized_keys(v);
        numeric |= n;
        twice |= t;
    }
    (numeric, twice)
}

#[test]
fn serialize_of_plain_values_matches_php_cli() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/serialize.json");
    let json: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("the fixture")).unwrap();
    assert_eq!(json["php"].as_str().map(|v| &v[..3]), Some("8.5"));
    let cases = json["cases"].as_array().unwrap();
    assert!(cases.len() >= 500, "{} cases", cases.len());
    let (mut numeric, mut twice, mut high) = (0, 0, 0);
    for (i, case) in cases.iter().enumerate() {
        let given = value(&case["value"]);
        let expected = hex(&case["serialized"]);
        let made = PhpObjectValues
            .serialize(&given)
            .unwrap_or_else(|e| panic!("case {i}: {e:?}"));
        assert_eq!(
            String::from_utf8_lossy(&made),
            String::from_utf8_lossy(&expected),
            "case {i}: serialize of {given:?}"
        );
        assert_eq!(made, expected, "case {i}: the bytes");
        let (n, t) = normalized_keys(&given);
        numeric += usize::from(n);
        twice += usize::from(t);
        high += usize::from(expected.iter().any(|b| *b >= 0x80));
    }
    // The fixture reaches each normalization and high bytes.
    assert!(
        numeric > 50 && twice > 20 && high > 50,
        "{numeric} {twice} {high}"
    );
}
