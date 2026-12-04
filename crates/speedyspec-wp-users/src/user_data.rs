//! `UserDataMapper` (Data Mapper): a `wp_users` row as the `stdClass` `$wpdb->get_row()` gives and the `users` cache
//! group holds, and back.

use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users_contracts::{Redacted, USER_COLUMNS, User, UserId};

use crate::php::prop;

/// Maps a [`User`] to the `stdClass` WordPress caches, and a cached entry back. It holds no state.
pub struct UserDataMapper;

fn text(bytes: &[u8]) -> PhpValue {
    PhpValue::Str(bytes.to_vec())
}

fn key(name: &str) -> PhpKey {
    PhpKey::Str(name.as_bytes().to_vec())
}

impl UserDataMapper {
    /// The `stdClass` `$wpdb->get_row( "SELECT * …" )` gives for `user`: every column a PHP string (or `null` for a
    /// `NULL` plugin column), in [`USER_COLUMNS`] order, then `spam` and `deleted` where the table has them, then
    /// the plugin's columns.
    pub fn to_data(user: &User) -> PhpValue {
        let id = user.id.0.to_string();
        let status = user.status.to_string();
        let columns: [&[u8]; 10] = [
            id.as_bytes(),
            &user.login,
            user.pass.expose(),
            &user.nicename,
            &user.email,
            &user.url,
            &user.registered,
            user.activation_key.expose(),
            status.as_bytes(),
            &user.display_name,
        ];
        let mut properties: Vec<(PhpKey, PhpValue)> = USER_COLUMNS
            .iter()
            .zip(columns)
            .map(|(name, value)| (key(name), text(value)))
            .collect();
        if let Some(spam) = user.spam {
            properties.push((key("spam"), text(spam.to_string().as_bytes())));
        }
        if let Some(deleted) = user.deleted {
            properties.push((key("deleted"), text(deleted.to_string().as_bytes())));
        }
        for (name, value) in &user.extra {
            properties.push((
                PhpKey::Str(name.clone()),
                value.as_deref().map_or(PhpValue::Null, text),
            ));
        }
        PhpValue::Object {
            class: "stdClass".into(),
            properties,
        }
    }

    /// The [`User`] a cached entry holds, read leniently: a missing field is empty, a numeric field is read as
    /// `(int)`. `None` for a value that isn't an object.
    pub fn from_data(data: &PhpValue) -> Option<User> {
        let PhpValue::Object { properties, .. } = data else {
            return None;
        };
        let bytes = |name: &str| prop(data, name).map(to_php_string).unwrap_or_default();
        let int =
            |name: &str| prop(data, name).map(speedyspec_php_serialize::semantics::to_php_int);
        let known = |k: &PhpKey| match k {
            PhpKey::Str(s) => {
                USER_COLUMNS.iter().any(|c| c.as_bytes() == s.as_slice())
                    || s.as_slice() == b"spam"
                    || s.as_slice() == b"deleted"
            }
            PhpKey::Int(_) => false,
        };
        Some(User {
            id: UserId(int("ID").unwrap_or(0)),
            login: bytes("user_login"),
            pass: Redacted::new(bytes("user_pass")),
            nicename: bytes("user_nicename"),
            email: bytes("user_email"),
            url: bytes("user_url"),
            registered: bytes("user_registered"),
            activation_key: Redacted::new(bytes("user_activation_key")),
            status: int("user_status").unwrap_or(0),
            display_name: bytes("display_name"),
            spam: int("spam"),
            deleted: int("deleted"),
            extra: properties
                .iter()
                .filter(|(k, _)| !known(k))
                .map(|(k, v)| {
                    let name = match k {
                        PhpKey::Str(s) => s.clone(),
                        PhpKey::Int(i) => i.to_string().into_bytes(),
                    };
                    let value = match v {
                        PhpValue::Null => None,
                        other => Some(to_php_string(other)),
                    };
                    (name, value)
                })
                .collect(),
        })
    }
}
