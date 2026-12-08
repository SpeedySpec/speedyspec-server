//! `wp_admin_save_user()`: adds or updates a user from the classic user forms' fields, as `edit_user()` does, line by
//! line (`user-actions.php` L78–L311 at the pin). Transaction Script; the user's fields are built as the reference
//! builds its `stdClass` and handed to `UserWrites` as the array `wp_insert_user()` and `wp_update_user()` read.
//!
//! The fields are slashed again first (`wp_slash()`), so the values the hooks see and the values stored are the
//! classic ones.

use std::collections::BTreeSet;

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_users_contracts::{Redacted, UserId, UserWrites};

use crate::errors::{FormErrors, failed, halt, unavailable, write_failed};
use crate::form::{
    FormFields, array_get, contact_methods, editable_role, php_empty, php_trim, php_truthy,
    role_promotes, wp_slash, wp_unslash,
};
use crate::{UsersPorts, user_by_id};

/// The `stdClass` `wp_admin_save_user()` builds: its properties in the order they were set.
#[derive(Default)]
struct UserData(Vec<(String, PhpValue)>);

impl UserData {
    fn set(&mut self, name: &str, value: PhpValue) {
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) => *old = value,
            None => self.0.push((name.to_owned(), value)),
        }
    }

    fn text(&mut self, name: &str, value: impl Into<Vec<u8>>) {
        self.set(name, PhpValue::Str(value.into()));
    }

    fn get(&self, name: &str) -> Option<&PhpValue> {
        self.0.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }

    fn to_php(&self) -> PhpValue {
        PhpValue::Array(
            self.0
                .iter()
                .map(|(n, v)| (PhpKey::Str(n.as_bytes().to_vec()), v.clone()))
                .collect(),
        )
    }

    fn from_php(value: &PhpValue) -> UserData {
        let PhpValue::Array(entries) = value else {
            return UserData::default();
        };
        UserData(
            entries
                .iter()
                .map(|(k, v)| {
                    let name = match k {
                        PhpKey::Str(name) => String::from_utf8_lossy(name).into_owned(),
                        PhpKey::Int(n) => n.to_string(),
                    };
                    (name, v.clone())
                })
                .collect(),
        )
    }
}

/// The text of a property, `''` when it is not set.
fn text_of(value: Option<&PhpValue>) -> String {
    value.map(crate::php_text).unwrap_or_default()
}

/// `wp_admin_save_user( $user_id, $fields )` for the current user `current`: the user's id, or the form's errors.
///
/// `target` 0 adds a user. A role outside `get_editable_roles()` answers `role_forbidden` (403) before anything
/// changes. A language pack that would be downloaded while `LanguagePacks` is unbound is treated as not downloaded,
/// and `language-packs` is added to `unavailable`. Run it inside the write scope; a port's failure answers
/// `user_write_failed`.
pub(crate) fn save_user(
    p: &UsersPorts,
    current: Option<UserId>,
    target: i64,
    fields: &FormFields,
    unavailable_areas: &mut BTreeSet<String>,
) -> Result<Result<i64, FormErrors>, AdminError> {
    let Some(writes) = p.writes.clone() else {
        return Err(unavailable("users"));
    };
    let caller = current.and_then(|u| u64::try_from(u.0).ok());
    let can = |cap: &str, args: &[Value]| p.identity.can(caller, cap, args);
    // The form as edit_user() read it from `$_POST`.
    let posted = |name: &str| fields.get(name).map(wp_slash);

    let update = target != 0;
    let mut user = UserData::default();
    if update {
        user.set("ID", PhpValue::Int(target));
        let Some(found) = user_by_id(p, target)? else {
            return Err(write_failed(p));
        };
        let login = String::from_utf8_lossy(&found.login).into_owned();
        user.text("user_login", wp_slash(&login));
    }
    if !update && let Some(login) = posted("user_login") {
        user.text(
            "user_login",
            p.people.sanitize_user(&wp_unslash(&login), true),
        );
    }

    let mut errors = FormErrors::default();
    let pass1 = posted("pass1").map(|p| php_trim(&p)).unwrap_or_default();
    let pass2 = posted("pass2").map(|p| php_trim(&p)).unwrap_or_default();

    if let Some(role) = posted("role")
        && can("promote_users", &[])
        && (!update || can("promote_user", &[Value::Int(target)]))
    {
        let new_role = p.helpers.sanitize_text_field(&role);
        // A sanitizer that died answered `''`, which would pass the check below and remove the role.
        halt(p)?;
        let roles = editable_roles(p, writes.as_ref())?;
        let potential = editable_role(&roles, &new_role);
        if !php_empty(&new_role) && potential.is_none() {
            return Err(error(
                "role_forbidden",
                p.helpers
                    .translate("Sorry, you are not allowed to give users that role."),
                403,
            ));
        }
        let promotes = role_promotes(potential);
        let own = current.is_some_and(|c| c.0 == target);
        if (p.multisite && can("manage_network_users", &[])) || !own || promotes {
            user.text("role", new_role);
        }
    }

    if let Some(email) = posted("email") {
        let email = wp_unslash(&email);
        if p.people.is_email(&email) {
            user.text("user_email", email);
        } else {
            errors.add(
                "invalid_email",
                p.helpers
                    .translate("<strong>Error:</strong> The email address is not correct."),
                Some("email"),
            );
        }
    }
    if let Some(url) = posted("url") {
        if php_empty(&url) || url == "http://" {
            user.text("user_url", "");
        } else {
            let url = p.people.sanitize_url(&url);
            let allowed = p.people.allowed_protocols().iter().any(|protocol| {
                url.len() > protocol.len()
                    && url.is_char_boundary(protocol.len())
                    && url[..protocol.len()].eq_ignore_ascii_case(protocol)
                    && url.as_bytes()[protocol.len()] == b':'
            });
            user.text(
                "user_url",
                if allowed {
                    url
                } else {
                    format!("http://{url}")
                },
            );
        }
    }
    for name in ["first_name", "last_name", "nickname", "display_name"] {
        if let Some(value) = posted(name) {
            user.text(name, p.helpers.sanitize_text_field(&value));
        }
    }
    if let Some(description) = posted("description") {
        user.text("description", php_trim(&description));
    }

    let methods = contact_methods(p, php_to_value(&user.to_php()))?;
    for method in methods {
        if let Some(value) = posted(&method) {
            user.text(&method, p.helpers.sanitize_text_field(&value));
        }
    }

    if let Some(locale) = posted("locale") {
        let mut locale = p.helpers.sanitize_text_field(&locale);
        if locale == "site-default" {
            locale = String::new();
        } else if locale.is_empty() {
            locale = "en_US".to_owned();
        } else if !p.people.available_languages().contains(&locale) {
            halt(p)?;
            locale = language_pack(p, caller, &locale, unavailable_areas)?;
        }
        user.text("locale", locale);
    }

    if update {
        for name in ["rich_editing", "syntax_highlighting", "infinite_scrolling"] {
            let off = posted(name).is_some_and(|v| v == "false");
            user.text(name, if off { "false" } else { "true" });
        }
        let color = match posted("admin_color") {
            Some(color) => p.helpers.sanitize_text_field(&color),
            None => "modern".to_owned(),
        };
        user.text("admin_color", color);
        let front = posted("admin_bar_front").is_some();
        user.text("show_admin_bar_front", if front { "true" } else { "false" });
    }
    let shortcuts = posted("comment_shortcuts").is_some_and(|v| v == "true");
    user.text("comment_shortcuts", if shortcuts { "true" } else { "" });
    let ssl = posted("use_ssl").is_some_and(|v| !php_empty(&v));
    user.set("use_ssl", PhpValue::Int(i64::from(ssl)));

    let login = user.get("user_login").map(crate::php_text);
    if login.as_deref() == Some("") {
        errors.add(
            "user_login",
            p.helpers
                .translate("<strong>Error:</strong> Please enter a username."),
            None,
        );
    }
    if update && user.get("nickname").is_none_or(|n| !php_truthy(n)) {
        errors.add(
            "nickname",
            p.helpers
                .translate("<strong>Error:</strong> Please enter a nickname."),
            None,
        );
    }

    let login = login.unwrap_or_default();
    halt(p)?;
    let (pass1, pass2) = p
        .form_hooks
        .check_passwords(&login, &Redacted::new(pass1), &Redacted::new(pass2))
        .map_err(|failure| failed(p, failure))?;
    let pass1 = String::from_utf8_lossy(pass1.expose()).into_owned();
    let pass2 = String::from_utf8_lossy(pass2.expose()).into_owned();

    if !update && php_empty(&pass1) {
        errors.add(
            "pass",
            p.helpers
                .translate("<strong>Error:</strong> Please enter a password."),
            Some("pass1"),
        );
    }
    if wp_unslash(&pass1).contains('\\') {
        errors.add(
            "pass",
            p.helpers.translate(
                "<strong>Error:</strong> Passwords may not contain the character \"\\\".",
            ),
            Some("pass1"),
        );
    }
    if (update || !php_empty(&pass1)) && pass1 != pass2 {
        errors.add(
            "pass",
            p.helpers.translate(
                "<strong>Error:</strong> Passwords do not match. Please enter the same password in both password fields.",
            ),
            Some("pass1"),
        );
    }
    if !php_empty(&pass1) {
        user.text("user_pass", pass1);
    }

    if !update
        && let Some(posted_login) = posted("user_login")
        && !php_truthy(
            &from_hook_value(
                &writes
                    .validate_username(&PhpValue::Str(posted_login.into_bytes()))
                    .map_err(|_| write_failed(p))?,
            )
            .map_err(|_| write_failed(p))?,
        )
    {
        errors.add(
            "user_login",
            p.helpers.translate(
                "<strong>Error:</strong> This username is invalid because it uses illegal characters. Please enter a valid username.",
            ),
            None,
        );
    }
    if !update
        && php_truthy(
            &from_hook_value(
                &writes
                    .username_exists(&PhpValue::Str(login.clone().into_bytes()))
                    .map_err(|_| write_failed(p))?,
            )
            .map_err(|_| write_failed(p))?,
        )
    {
        errors.add(
            "user_login",
            p.helpers.translate(
                "<strong>Error:</strong> This username is already registered. Please choose another one.",
            ),
            None,
        );
    }

    let illegal = p
        .hooks
        .apply_filters("illegal_user_logins", &[Value::List(Vec::new())])
        .map_err(|failure| failed(p, failure))?;
    let lower = login.to_lowercase();
    if illegal_logins(&illegal)
        .iter()
        .any(|name| name.to_lowercase() == lower)
    {
        errors.add(
            "invalid_username",
            p.helpers
                .translate("<strong>Error:</strong> Sorry, that username is not allowed."),
            None,
        );
    }

    let email = text_of(user.get("user_email"));
    if php_empty(&email) {
        errors.add(
            "empty_email",
            p.helpers
                .translate("<strong>Error:</strong> Please enter an email address."),
            Some("email"),
        );
    } else if !p.people.is_email(&email) {
        errors.add(
            "invalid_email",
            p.helpers
                .translate("<strong>Error:</strong> The email address is not correct."),
            Some("email"),
        );
    } else {
        let owner = writes
            .email_exists(&PhpValue::Str(email.into_bytes()))
            .map_err(|_| write_failed(p))?;
        let owner = from_hook_value(&owner).map_err(|_| write_failed(p))?;
        let taken = match owner {
            PhpValue::Int(owner) => !update || owner != target,
            other => php_truthy(&other),
        };
        if taken {
            errors.add(
                "email_exists",
                p.helpers.translate(
                    "<strong>Error:</strong> This email is already registered. Please choose another one.",
                ),
                Some("email"),
            );
        }
    }

    halt(p)?;
    let (errors, userdata) = p
        .form_hooks
        .profile_update_errors(&errors, update, &user.to_php())
        .map_err(|failure| failed(p, failure))?;
    if errors.has_errors() {
        return Ok(Err(errors));
    }
    let user = UserData::from_php(&userdata);

    halt(p)?;
    if update {
        let saved = writes
            .update_user(&user.to_php())
            .map_err(|_| write_failed(p))?;
        return Ok(saved.map_err(form_errors));
    }
    let created = writes
        .insert_user(&user.to_php())
        .map_err(|_| write_failed(p))?;
    let notify = if posted("send_user_notification").is_some() {
        "both"
    } else {
        "admin"
    };
    let id = match &created {
        Ok(id) => Value::Int(*id),
        Err(_) => Value::Null,
    };
    p.hooks
        .do_action("edit_user_created_user", &[id, Value::from(notify)])
        .map_err(|failure| failed(p, failure))?;
    Ok(created.map_err(form_errors))
}

/// A `WP_Error` of `wp_insert_user()` or `wp_update_user()`, as the form's errors.
fn form_errors(e: speedyspec_wp_users_contracts::UserWriteError) -> FormErrors {
    let field = match &e.data {
        data @ PhpValue::Array(_) => array_get(data, "form-field").map(crate::php_text),
        _ => None,
    };
    let mut errors = FormErrors::default();
    errors.add(&e.code, e.message, field.as_deref());
    errors
}

/// `get_editable_roles()`, as a PHP value.
pub(crate) fn editable_roles(
    p: &UsersPorts,
    writes: &dyn UserWrites,
) -> Result<PhpValue, AdminError> {
    let roles = writes.editable_roles().map_err(|_| write_failed(p))?;
    from_hook_value(&roles).map_err(|_| write_failed(p))
}

/// The locale a profile keeps when it is not installed: with `install_languages` and `wp_can_install_language_pack()`,
/// the pack's download, `''` when it fails; `''` otherwise. `LanguagePacks` unbound: not downloaded, and
/// `language-packs` noted.
fn language_pack(
    p: &UsersPorts,
    caller: Option<u64>,
    locale: &str,
    unavailable_areas: &mut BTreeSet<String>,
) -> Result<String, AdminError> {
    if !p.identity.can(caller, "install_languages", &[]) {
        return Ok(String::new());
    }
    let Some(packs) = &p.language_packs else {
        unavailable_areas.insert("language-packs".to_owned());
        return Ok(String::new());
    };
    if !packs.can_install().map_err(|_| write_failed(p))? {
        return Ok(String::new());
    }
    Ok(match packs.download(locale).map_err(|_| write_failed(p))? {
        Some(_) => locale.to_owned(),
        None => String::new(),
    })
}

/// `(array) apply_filters( 'illegal_user_logins', array() )`, as text.
fn illegal_logins(value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items.iter().filter_map(scalar_text).collect(),
        Value::Map(entries) => entries.values().filter_map(scalar_text).collect(),
        Value::Null => Vec::new(),
        other => scalar_text(other).into_iter().collect(),
    }
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Int(n) => Some(n.to_string()),
        Value::Bool(true) => Some("1".to_owned()),
        Value::Bool(false) => Some(String::new()),
        _ => None,
    }
}

/// A PHP value as the shell's hooks are given one.
pub(crate) fn php_to_value(value: &PhpValue) -> Value {
    match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(n) => Value::Int(*n),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::Str(bytes) => Value::from(String::from_utf8_lossy(bytes).into_owned()),
        PhpValue::Array(entries) => Value::Map(
            entries
                .iter()
                .map(|(k, v)| {
                    let key = match k {
                        PhpKey::Str(name) => String::from_utf8_lossy(name).into_owned(),
                        PhpKey::Int(n) => n.to_string(),
                    };
                    (key, php_to_value(v))
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}
