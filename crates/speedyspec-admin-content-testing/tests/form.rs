//! `form_values()`: a request's JSON fields as the classic form's strings, as the posts controller's
//! `form_values()` makes them (survey "Route 1", step 3).

mod support;

use indexmap::IndexMap;
use speedyspec_admin_content::{FormShapeError, FormValue, FormValues, form_values};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use support::fakes::{World, s};

fn text(t: &str) -> FormValue {
    FormValue::Text(t.to_owned())
}

const ALLOWED: &[&str] = &[
    "post_title",
    "comment_status",
    "ping_status",
    "menu_order",
    "post_password",
    "sticky",
    "post_category",
    "tax_input",
];
const ARRAYS: &[&str] = &["post_category", "tax_input"];

#[test]
fn scalars_become_the_strings_a_form_posts() {
    let fields = Value::map([
        ("post_title", s("Hello")),
        ("sticky", Value::Bool(true)),
        ("comment_status", Value::Bool(false)),
        ("ping_status", Value::Null),
        ("menu_order", Value::Int(3)),
        ("post_password", Value::Float(1.5)),
    ]);
    let values = form_values(&fields, ALLOWED, ARRAYS).unwrap();
    assert_eq!(
        values,
        FormValues(IndexMap::from([
            ("post_title".to_owned(), text("Hello")),
            ("sticky".to_owned(), text("1")),
            ("comment_status".to_owned(), text("")),
            ("menu_order".to_owned(), text("3")),
            ("post_password".to_owned(), text("1.5")),
        ]))
    );
}

#[test]
fn fields_outside_the_allowed_ones_are_dropped() {
    let fields = Value::map([("post_title", s("A")), ("post_author", Value::Int(9))]);
    let values = form_values(&fields, ALLOWED, ARRAYS).unwrap();
    assert_eq!(values.0.keys().collect::<Vec<_>>(), ["post_title"]);
}

#[test]
fn array_fields_keep_their_nested_strings() {
    let fields = Value::map([
        (
            "post_category",
            Value::List(vec![Value::Int(1), s("4"), Value::Bool(true)]),
        ),
        (
            "tax_input",
            Value::map([
                (
                    "category",
                    Value::List(vec![Value::Int(2), Value::Null, Value::Int(5)]),
                ),
                ("post_tag", s("red, blue")),
                (
                    "genre",
                    Value::List(vec![s("a"), Value::List(vec![s("deep")])]),
                ),
            ]),
        ),
    ]);
    let values = form_values(&fields, ALLOWED, ARRAYS).unwrap();
    assert_eq!(
        values.get("post_category"),
        Some(&FormValue::List(vec![text("1"), text("4"), text("1")]))
    );
    let FormValue::Map(tax) = values.get("tax_input").unwrap() else {
        panic!("tax_input is keyed by taxonomy");
    };
    // null and nested arrays are left out of an item, its other keys kept (array_filter()).
    assert_eq!(
        tax["category"],
        FormValue::Map(IndexMap::from([
            ("0".to_owned(), text("2")),
            ("2".to_owned(), text("5")),
        ]))
    );
    assert_eq!(tax["post_tag"], text("red, blue"));
    assert_eq!(
        tax["genre"],
        FormValue::Map(IndexMap::from([("0".to_owned(), text("a"))]))
    );
}

#[test]
fn an_array_in_a_scalar_field_has_the_wrong_shape() {
    let fields = Value::map([("post_title", Value::List(vec![s("A")]))]);
    assert_eq!(
        form_values(&fields, ALLOWED, ARRAYS),
        Err(FormShapeError {
            field: "post_title".to_owned()
        })
    );
}

#[test]
fn a_scalar_in_an_array_field_has_the_wrong_shape() {
    let fields = Value::map([("post_title", s("A")), ("post_category", s("1,2"))]);
    let refused = form_values(&fields, ALLOWED, ARRAYS).unwrap_err();
    assert_eq!(refused.field, "post_category");
    assert_eq!(
        refused.error(&World::default().ports()),
        AdminError::Handler {
            code: "rest_invalid_param".to_owned(),
            message: "The field post_category does not have the form's shape.".to_owned(),
            status: 400,
        }
    );
}

#[test]
fn the_form_goes_to_php_with_integer_keys_and_slashed_on_request() {
    let fields = Value::map([
        ("post_title", s("It's \"quoted\" \\ here")),
        (
            "tax_input",
            Value::map([("category", Value::List(vec![Value::Int(7)]))]),
        ),
    ]);
    let values = form_values(&fields, ALLOWED, ARRAYS).unwrap();
    let str_key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    let php_str = |t: &str| PhpValue::Str(t.as_bytes().to_vec());
    let tax = PhpValue::Array(vec![(
        str_key("category"),
        PhpValue::Array(vec![(PhpKey::Int(0), php_str("7"))]),
    )]);
    assert_eq!(
        values.to_php(),
        PhpValue::Array(vec![
            (str_key("post_title"), php_str("It's \"quoted\" \\ here")),
            (str_key("tax_input"), tax.clone()),
        ])
    );
    assert_eq!(
        values.slashed(),
        PhpValue::Array(vec![
            (
                str_key("post_title"),
                php_str("It\\'s \\\"quoted\\\" \\\\ here")
            ),
            (str_key("tax_input"), tax),
        ])
    );
}
