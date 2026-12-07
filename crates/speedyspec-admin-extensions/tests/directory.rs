//! A directory answer (`plugins_api()`, `themes_api()`), a PHP value, as the routes read it.

use speedyspec_admin_extensions::{php_value, str_field};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};

fn key(k: &str) -> PhpKey {
    PhpKey::Str(k.as_bytes().to_vec())
}

fn string(v: &str) -> PhpValue {
    PhpValue::Str(v.as_bytes().to_vec())
}

#[test]
fn php_values_convert_as_json_encode_does() {
    let answer = PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (key("name"), string("Akismet")),
            (key("rating"), PhpValue::Float(92.5)),
            (key("active_installs"), PhpValue::Int(5)),
            (key("tested"), PhpValue::Bool(true)),
            (key("banners"), PhpValue::Array(vec![])),
            (
                key("tags"),
                PhpValue::Array(vec![
                    (PhpKey::Int(0), string("spam")),
                    (PhpKey::Int(1), string("comments")),
                ]),
            ),
            (
                key("sparse"),
                PhpValue::Array(vec![(PhpKey::Int(1), string("b"))]),
            ),
            (
                key("sections"),
                PhpValue::Array(vec![(key("description"), string("<p>Hi</p>"))]),
            ),
            (
                key("empty_object"),
                PhpValue::Object {
                    class: "stdClass".into(),
                    properties: vec![],
                },
            ),
            (key("nothing"), PhpValue::Null),
        ],
    };

    assert_eq!(
        php_value(&answer),
        Value::map([
            ("name", Value::from("Akismet")),
            ("rating", Value::Float(92.5)),
            ("active_installs", Value::Int(5)),
            ("tested", Value::Bool(true)),
            ("banners", Value::List(vec![])),
            (
                "tags",
                Value::List(vec![Value::from("spam"), Value::from("comments")])
            ),
            ("sparse", Value::map([("1", Value::from("b"))])),
            (
                "sections",
                Value::map([("description", Value::from("<p>Hi</p>"))])
            ),
            ("empty_object", Value::Map(Default::default())),
            ("nothing", Value::Null),
        ])
    );
}

#[test]
fn str_field_reads_objects_and_arrays() {
    let object = php_value(&PhpValue::Object {
        class: "stdClass".into(),
        properties: vec![
            (key("version"), string("5.3")),
            (key("num_ratings"), PhpValue::Int(12)),
            (key("sections"), PhpValue::Array(vec![])),
            (key("homepage"), PhpValue::Null),
        ],
    });
    assert_eq!(str_field(&object, "version").as_deref(), Some("5.3"));
    assert_eq!(str_field(&object, "num_ratings").as_deref(), Some("12"));
    assert_eq!(str_field(&object, "sections"), None);
    assert_eq!(str_field(&object, "homepage"), None);
    assert_eq!(str_field(&object, "missing"), None);

    let array = php_value(&PhpValue::Array(vec![(key("version"), string("1.0"))]));
    assert_eq!(str_field(&array, "version").as_deref(), Some("1.0"));
    assert_eq!(str_field(&Value::from("version"), "version"), None);
}
