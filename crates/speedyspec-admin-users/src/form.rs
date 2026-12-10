//! The classic user forms' fields (Add User, Profile, Edit User), as the routes read them: the form's known names only,
//! each value as the form posts it (`form_fields()`), and the names themselves (`wp_admin_user_fields()`), the
//! contact methods through `user_contactmethods`. With PHP's string helpers the reference's save leans on
//! (`wp_slash()`, `wp_unslash()`, `trim()`, `empty()`).

use std::collections::BTreeMap;
use std::fmt;

use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_users_contracts::UserId;

use crate::UsersPorts;
use crate::errors::failed;

/// The classic forms' own fields, before the contact methods (`wp_admin_user_fields()`).
const FIELDS: [&str; 20] = [
    "user_login",
    "email",
    "first_name",
    "last_name",
    "nickname",
    "display_name",
    "url",
    "description",
    "pass1",
    "pass2",
    "role",
    "locale",
    "rich_editing",
    "syntax_highlighting",
    "infinite_scrolling",
    "admin_color",
    "admin_bar_front",
    "comment_shortcuts",
    "use_ssl",
    "send_user_notification",
];

/// A user form's fields, as the form posts them: each a string, an unchecked box absent. Unslashed.
///
/// `Debug` hides the passwords.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FormFields(pub BTreeMap<String, String>);

impl FormFields {
    /// `form_fields( $given, $names )`: the names in `names` only, each scalar value a string (`true` is `"1"`), a
    /// `false` one left out (an unchecked box is not posted); anything that is not an object gives no fields.
    pub fn from_json(given: &Value, names: &[&str]) -> Self {
        let mut fields = BTreeMap::new();
        if let Value::Map(entries) = given {
            for (name, value) in entries {
                if !names.contains(&name.as_str()) {
                    continue;
                }
                let text = match value {
                    Value::Bool(true) => "1".to_owned(),
                    Value::String(text) => text.clone(),
                    Value::Int(n) => n.to_string(),
                    Value::Float(f) => php_float(*f),
                    _ => continue,
                };
                fields.insert(name.clone(), text);
            }
        }
        FormFields(fields)
    }

    /// The field, when the form posted it (`isset()`).
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(String::as_str)
    }
}

impl fmt::Debug for FormFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut map = f.debug_map();
        for (name, value) in &self.0 {
            if name == "pass1" || name == "pass2" {
                map.entry(name, &"Redacted(..)");
            } else {
                map.entry(name, value);
            }
        }
        map.finish()
    }
}

/// PHP's `(string)` of a float, for the values a form may be given (`1.5` is `"1.5"`, `2.0` is `"2"`).
fn php_float(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e15 {
        format!("{}", f as i64)
    } else {
        f.to_string()
    }
}

/// `wp_admin_user_fields()`: the forms' fields, then the contact methods (`wp_get_user_contact_methods( $user )`,
/// its `user_contactmethods` filter given `user`'s fields, or null). A filter that fails answers its failure.
pub fn user_field_names(p: &UsersPorts, user: Option<UserId>) -> Result<Vec<String>, AdminError> {
    let user = match user {
        Some(id) => Value::Int(id.0),
        None => Value::Null,
    };
    let mut names: Vec<String> = FIELDS.iter().map(|f| (*f).to_owned()).collect();
    names.extend(contact_methods(p, user)?);
    Ok(names)
}

/// `array_keys( wp_get_user_contact_methods( $user ) )`: core's methods (AIM, Yahoo IM and Jabber for a site
/// installed before 3.6, none otherwise), then the `user_contactmethods` filter's, given `user`.
pub(crate) fn contact_methods(p: &UsersPorts, user: Value) -> Result<Vec<String>, AdminError> {
    let installed = p
        .options
        .get_option("initial_db_version", None)
        .ok()
        .and_then(|v| from_hook_value(&v).ok())
        .map_or(0, |v| php_int(&v));
    let methods = if installed < 23588 {
        Value::map([
            ("aim", Value::from(p.helpers.translate("AIM"))),
            ("yim", Value::from(p.helpers.translate("Yahoo IM"))),
            (
                "jabber",
                Value::from(p.helpers.translate("Jabber / Google Talk")),
            ),
        ])
    } else {
        Value::List(Vec::new())
    };
    let filtered = p
        .hooks
        .apply_filters("user_contactmethods", &[methods, user])
        .map_err(|failure| failed(p, failure))?;
    Ok(match filtered {
        Value::Map(entries) => entries.keys().cloned().collect(),
        Value::List(items) => (0..items.len()).map(|i| i.to_string()).collect(),
        _ => Vec::new(),
    })
}

/// PHP's `(int)` of a scalar.
pub(crate) fn php_int(value: &PhpValue) -> i64 {
    match value {
        PhpValue::Int(n) => *n,
        PhpValue::Bool(b) => i64::from(*b),
        PhpValue::Float(f) => *f as i64,
        PhpValue::Str(bytes) => {
            let text = String::from_utf8_lossy(bytes);
            let text = text.trim_start();
            let end = text
                .char_indices()
                .find(|(i, c)| !(c.is_ascii_digit() || (*i == 0 && (*c == '-' || *c == '+'))))
                .map_or(text.len(), |(i, _)| i);
            text[..end].parse().unwrap_or(0)
        }
        _ => 0,
    }
}

/// PHP's truthiness of a value.
pub(crate) fn php_truthy(value: &PhpValue) -> bool {
    match value {
        PhpValue::Null => false,
        PhpValue::Bool(b) => *b,
        PhpValue::Int(n) => *n != 0,
        PhpValue::Float(f) => *f != 0.0,
        PhpValue::Str(bytes) => !(bytes.is_empty() || bytes.as_slice() == b"0"),
        PhpValue::Array(items) => !items.is_empty(),
        _ => true,
    }
}

/// `wp_slash( $text )`: `addslashes()`.
pub(crate) fn wp_slash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\'' | '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0' => out.push_str("\\0"),
            c => out.push(c),
        }
    }
    out
}

/// `wp_unslash( $text )`: `stripslashes()`.
pub(crate) fn wp_unslash(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('0') => out.push('\0'),
            Some(next) => out.push(next),
            None => {}
        }
    }
    out
}

/// PHP's `trim( $text )`: spaces, tabs, line breaks, NUL and vertical tabs at both ends.
pub(crate) fn php_trim(text: &str) -> String {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0B'])
        .to_owned()
}

/// PHP's `empty()` of a string: `""` or `"0"`.
pub(crate) fn php_empty(text: &str) -> bool {
    text.is_empty() || text == "0"
}

/// `$editable_roles[ $role ]` of `get_editable_roles()`'s answer: the role's entry when it is set and not empty.
pub(crate) fn editable_role<'a>(roles: &'a PhpValue, role: &str) -> Option<&'a PhpValue> {
    let PhpValue::Array(entries) = roles else {
        return None;
    };
    let key = php_key(role);
    entries
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
        .filter(|v| php_truthy(v))
}

/// Whether a role's `get_editable_roles()` entry has `promote_users` (`$wp_roles->role_objects[ $role ]->has_cap(
/// 'promote_users' )`, read from the entry's capabilities); `None`, no role, has none.
pub(crate) fn role_promotes(entry: Option<&PhpValue>) -> bool {
    entry
        .and_then(|r| array_get(r, "capabilities"))
        .and_then(|caps| array_get(caps, "promote_users"))
        .is_some_and(php_truthy)
}

/// `$array[ $name ]` of a PHP array value.
pub(crate) fn array_get<'a>(value: &'a PhpValue, name: &str) -> Option<&'a PhpValue> {
    let PhpValue::Array(entries) = value else {
        return None;
    };
    let key = php_key(name);
    entries.iter().find(|(k, _)| *k == key).map(|(_, v)| v)
}

/// A PHP array key for `name`: a decimal integer string is an integer key, as PHP makes it.
fn php_key(name: &str) -> PhpKey {
    match name.parse::<i64>() {
        Ok(n) if n.to_string() == name => PhpKey::Int(n),
        _ => PhpKey::Str(name.as_bytes().to_vec()),
    }
}
