//! The term screens' messages: `wp_admin_term_updated_messages()` (the `term_updated_messages` filter) and
//! `wp_admin_term_message()`.

use speedyspec_admin_content::{ContentPorts, php_string};
use speedyspec_operation_contracts::Value;

/// One taxonomy's messages, 0 unused.
fn set(p: &ContentPorts, texts: [&str; 6]) -> Value {
    Value::List(
        std::iter::once(Value::from(""))
            .chain(texts.iter().map(|t| Value::from(p.helpers.translate(t))))
            .collect(),
    )
}

/// `wp_admin_term_updated_messages()`: `_item`, `category` and `post_tag`, translated, through
/// `term_updated_messages`; `None` when the filter fails (`_wp_admin_capture_value()`'s default).
fn updated_messages(p: &ContentPorts) -> Option<Value> {
    let messages = Value::map([
        (
            "_item",
            set(
                p,
                [
                    "Item added.",
                    "Item deleted.",
                    "Item updated.",
                    "Item not added.",
                    "Item not updated.",
                    "Items deleted.",
                ],
            ),
        ),
        (
            "category",
            set(
                p,
                [
                    "Category added.",
                    "Category deleted.",
                    "Category updated.",
                    "Category not added.",
                    "Category not updated.",
                    "Categories deleted.",
                ],
            ),
        ),
        (
            "post_tag",
            set(
                p,
                [
                    "Tag added.",
                    "Tag deleted.",
                    "Tag updated.",
                    "Tag not added.",
                    "Tag not updated.",
                    "Tags deleted.",
                ],
            ),
        ),
    ]);
    p.hooks
        .apply_filters("term_updated_messages", &[messages])
        .ok()
}

/// `$array[ $key ]` of a PHP array: a map's entry, or a list's item at an integer key.
fn entry<'a>(array: &'a Value, key: &str) -> Option<&'a Value> {
    match array {
        Value::Map(map) => map.get(key),
        Value::List(items) => key.parse::<usize>().ok().and_then(|i| items.get(i)),
        _ => None,
    }
    .filter(|value| !matches!(value, Value::Null))
}

/// `wp_admin_term_message( $taxonomy, $index )`, isolated as `_wp_admin_capture_value()` runs it: the taxonomy's own
/// message, or the `_item` one when the taxonomy has no messages of its own; `None` when there is none, or the
/// filter or a helper inside the capture failed. The `(array)` cast of what the filter gives: anything but an array has no messages.
pub fn term_message(p: &ContentPorts, taxonomy: &str, index: u8) -> Option<String> {
    let messages = updated_messages(p);
    // A helper that failed inside the capture (a `__()` that died) is the capture's: it answers its default, `null`,
    // and does not fail the route.
    if p.helpers.take_failure().is_some() {
        return None;
    }
    let messages = messages?;
    let index = index.to_string();
    let own = entry(&messages, taxonomy);
    if let Some(message) = own.and_then(|set| entry(set, &index)) {
        return Some(php_string(message));
    }
    if own.is_none()
        && let Some(message) = entry(&messages, "_item").and_then(|set| entry(set, &index))
    {
        return Some(php_string(message));
    }
    None
}
