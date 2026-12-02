//! `UserMapper` (Data Mapper): a `wp_users` row, as `$wpdb` reads it, to the `User` entity (WordPress 7.2-RC2).

use speedyspec_wp_db_contracts::WpRow;
use speedyspec_wp_users_contracts::{Redacted, User, UserError, UserId};

/// Maps a row to the entity. It holds no state.
pub struct UserMapper;

/// The columns the entity has a field for; the rest go into `extra`, in table order.
const KNOWN: [&str; 12] = [
    "ID",
    "user_login",
    "user_pass",
    "user_nicename",
    "user_email",
    "user_url",
    "user_registered",
    "user_activation_key",
    "user_status",
    "display_name",
    "spam",
    "deleted",
];

/// PHP's `(int)` of a numeric column's text: the leading digits (with a sign), `0` when there are none.
fn php_int(bytes: &[u8]) -> i64 {
    let text = std::str::from_utf8(bytes).unwrap_or("").trim_start();
    let (sign, rest) = match text.as_bytes().first() {
        Some(b'-') => (-1, &text[1..]),
        Some(b'+') => (1, &text[1..]),
        _ => (1, text),
    };
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse::<i64>().map_or(0, |n| sign * n)
}

impl UserMapper {
    /// The entity a `SELECT *` row holds. A `NULL` text column is `""`, as PHP's `(string) null` is; a row without a
    /// numeric `ID` is corruption.
    pub fn to_entity(row: &WpRow) -> Result<User, UserError> {
        let get = |name: &str| row.get(name);
        let text = |name: &str| get(name).cloned().flatten().unwrap_or_default();
        let id = get("ID")
            .and_then(Option::as_ref)
            .and_then(|b| std::str::from_utf8(b).ok())
            .and_then(|s| s.parse::<i64>().ok())
            .ok_or_else(|| UserError::Database("a users row has no usable ID".into()))?;
        let optional = |name: &str| get(name).map(|v| php_int(v.as_deref().unwrap_or_default()));
        Ok(User {
            id: UserId(id),
            login: text("user_login"),
            pass: Redacted::new(text("user_pass")),
            nicename: text("user_nicename"),
            email: text("user_email"),
            url: text("user_url"),
            registered: text("user_registered"),
            activation_key: Redacted::new(text("user_activation_key")),
            status: php_int(&text("user_status")),
            display_name: text("display_name"),
            spam: optional("spam"),
            deleted: optional("deleted"),
            extra: row
                .fields
                .iter()
                .filter(|(name, _)| !KNOWN.contains(&name.as_str()))
                .map(|(name, value)| (name.as_bytes().to_vec(), value.clone()))
                .collect(),
        })
    }
}
