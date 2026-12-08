//! `GET ss-admin-api/v1/users/{id}/application-passwords` (operation `ss-admin-api/users-application-passwords`;
//! `get_application_passwords()`, `wp_admin_application_password_rows()`): a user's application passwords as the
//! Profile and Edit User form lists them, newest first, each column as `WP_Application_Passwords_List_Table` prints
//! it, made text. Never the hash, never a password: [`ApplicationPassword`] holds neither.
//!
//! An operation: its permission check fires `enable_edit_any_user_configuration` on a network.

use speedyspec_admin::text::list_table_text;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::{ApplicationPassword, UserId};

use crate::errors::{checked, internal};
use crate::permissions::check_user_edit;
use crate::{UsersPorts, UsersPortsFactory, route_id};

/// The area an unbound `ApplicationPasswords` names.
pub(crate) const AREA: &str = "application-passwords";

/// What an empty column prints: `&mdash;`, as text.
const DASH: &str = "\u{2014}";

/// The handler of `ss-admin-api/users-application-passwords`.
pub(crate) struct ApplicationPasswordRows {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for ApplicationPasswordRows {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let answer = rows(&p, call.user, route_id(call));
        checked(&p, answer.map(AdminReply::ok))
    }
}

/// `get_application_passwords_permissions_check()` (`check_user_edit()`, then `list_app_passwords` for the user,
/// `rest_cannot_list_application_passwords`), then `{items}`. Unbound, a read: `{items: [], unavailable}`.
fn rows(p: &UsersPorts, user: Option<u64>, target: i64) -> Result<Value, AdminError> {
    check_user_edit(p, user, target, None)?;
    if !p
        .identity
        .can(user, "list_app_passwords", &[Value::Int(target)])
    {
        return Err(error(
            "rest_cannot_list_application_passwords",
            p.helpers.translate(
                "Sorry, you are not allowed to list application passwords for this user.",
            ),
            403,
        ));
    }
    let Some(passwords) = &p.app_passwords else {
        return Ok(Value::map([
            ("items", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![Value::from(AREA)])),
        ]));
    };
    let items = passwords.list(UserId(target)).map_err(|_| internal(p))?;
    Ok(Value::map([(
        "items",
        Value::List(items.iter().rev().map(|item| row(p, item)).collect()),
    )]))
}

/// One row: the list table's `column_name()`, `column_created()`, `column_last_used()` and `column_last_ip()`, each
/// made text (`_wp_admin_list_table_text()`).
fn row(p: &UsersPorts, item: &ApplicationPassword) -> Value {
    let text = |html: &str| list_table_text(p.text.as_ref(), html);
    let day = |time: Option<i64>| match time.filter(|t| *t != 0) {
        Some(time) => text(&p.people.date_i18n(&p.helpers.translate("F j, Y"), time)),
        None => DASH.to_owned(),
    };
    let ip = match item
        .last_ip
        .as_deref()
        .filter(|ip| !ip.is_empty() && *ip != "0")
    {
        Some(ip) => text(ip),
        None => DASH.to_owned(),
    };
    Value::map([
        ("uuid", Value::from(item.uuid.as_str())),
        ("name", Value::from(text(&esc_html(&item.name)))),
        ("created", Value::from(day(Some(item.created)))),
        ("lastUsed", Value::from(day(item.last_used))),
        ("lastIp", Value::from(ip)),
    ])
}

/// `esc_html( $text )` as far as the text it is made back into can tell: `<`, `>`, `"` and `'` as entities, `&`
/// left alone (`esc_html()` does not encode an entity twice, and a bare `&` it encodes decodes back to itself), so
/// the name's markup stays text.
fn esc_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#039;"),
            c => out.push(c),
        }
    }
    out
}
