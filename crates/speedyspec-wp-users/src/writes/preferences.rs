//! `wp_register_persisted_preferences_meta()` (user.php L5274-L5307).

use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_users_contracts::UserError;

use super::{UserWritingPorts, key, text};

/// An array of string-keyed entries.
fn arr(entries: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(entries.into_iter().map(|(k, v)| (key(k), v)).collect())
}

/// `register_meta( 'user', $wpdb->get_blog_prefix() . 'persisted_preferences', … )` with RC2's arguments.
pub fn register_persisted_preferences_meta(ports: &UserWritingPorts) -> Result<(), UserError> {
    let read = &ports.read;
    let mut meta_key = read.sites.blog_prefix(read.sites.current_blog_id()?)?;
    meta_key.extend_from_slice(b"persisted_preferences");
    let description = read
        .translator
        .translate("The date and time the preferences were updated.", None)?;
    let args = arr(vec![
        ("type", text(b"object")),
        ("single", PhpValue::Bool(true)),
        (
            "show_in_rest",
            arr(vec![
                ("name", text(b"persisted_preferences")),
                ("type", text(b"object")),
                (
                    "schema",
                    arr(vec![
                        ("type", text(b"object")),
                        (
                            "context",
                            PhpValue::Array(vec![(
                                speedyspec_php_serialize::PhpKey::Int(0),
                                text(b"edit"),
                            )]),
                        ),
                        (
                            "properties",
                            arr(vec![(
                                "_modified",
                                arr(vec![
                                    ("description", text(description.as_bytes())),
                                    ("type", text(b"string")),
                                    ("format", text(b"date-time")),
                                    ("readonly", PhpValue::Bool(false)),
                                ]),
                            )]),
                        ),
                        ("additionalProperties", PhpValue::Bool(true)),
                    ]),
                ),
            ]),
        ),
    ]);
    ports.registration.register_meta("user", &meta_key, &args)?;
    Ok(())
}
