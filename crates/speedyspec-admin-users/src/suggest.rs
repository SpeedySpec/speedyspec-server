//! `GET ss-admin-api/v1/users/suggest` (operation `ss-admin-api/users-suggest`; `suggest_items()`,
//! `wp_admin_can_suggest_users()`, `wp_admin_suggest_users()`): the users the Add Existing User field suggests, as
//! `wp_ajax_autocomplete_user()` finds them: each a `label` (login and email) and a `value`.
//!
//! An operation: whether a site administrator is suggested users is the filter `autocomplete_users_for_site_admins`.
//! The reference asks it again inside `wp_admin_suggest_users()`, after the permission callback, so it fires twice.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::truthy;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};

use crate::errors::{checked, failed, internal, invalid_params, not_of_type};
use crate::form::array_get;
use crate::permissions::check_capability;
use crate::{UsersPorts, UsersPortsFactory, param, php_text};

/// The header naming the areas a list answer could not read.
const UNAVAILABLE_HEADER: &str = "X-SS-Admin-Unavailable";

/// The handler of `ss-admin-api/users-suggest`.
pub(crate) struct SuggestUsers {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for SuggestUsers {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        // `term`, `autocomplete_type` and `autocomplete_field` are strings, checked before the permission.
        let mut refused = Vec::new();
        let mut text = |name: &'static str| match param(call, name) {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => {
                refused.push(not_of_type(&p, name, "string"));
                None
            }
        };
        let term = text("term").unwrap_or_default();
        let kind = text("autocomplete_type").unwrap_or_else(|| "add".to_owned());
        let field = text("autocomplete_field").unwrap_or_else(|| "user_login".to_owned());
        if !refused.is_empty() {
            return Ok(invalid_params(&p, &refused));
        }
        let answer = suggest(&p, call.user, &term, &kind, &field);
        checked(&p, answer)
    }
}

/// What a suggestion answers: the users, and the areas that could not be read.
struct Suggestions {
    users: Vec<Value>,
    unavailable: Option<&'static str>,
}

impl Suggestions {
    fn none() -> Self {
        Suggestions {
            users: Vec::new(),
            unavailable: None,
        }
    }

    fn missing(area: &'static str) -> Self {
        Suggestions {
            users: Vec::new(),
            unavailable: Some(area),
        }
    }

    /// A list body takes the unavailable area in the header (R8).
    fn into_reply(self) -> AdminReply {
        let mut reply = AdminReply::ok(Value::List(self.users));
        if let Some(area) = self.unavailable {
            reply.headers.push((UNAVAILABLE_HEADER.into(), area.into()));
        }
        reply
    }
}

/// `suggest_permissions_check()` (signed in, then `wp_admin_can_suggest_users()`), then `wp_admin_suggest_users()`.
fn suggest(
    p: &UsersPorts,
    user: Option<u64>,
    term: &str,
    kind: &str,
    field: &str,
) -> Result<AdminReply, AdminError> {
    check_capability(p, user, "exist", "")?;
    match can_suggest(p, user)? {
        Some(true) => {}
        Some(false) => {
            return Err(error(
                "user_forbidden",
                p.helpers
                    .translate("Sorry, you are not allowed to do that."),
                403,
            ));
        }
        // Whether the network is large cannot be told: nothing is suggested.
        None => return Ok(Suggestions::missing("membership").into_reply()),
    }
    suggest_users(p, user, term, kind, field).map(Suggestions::into_reply)
}

/// `wp_admin_can_suggest_users()`: on multisite, with `promote_users`, on a network that is not large, for a network
/// administrator or with the filter. `None` when it would be allowed but `SiteMembership` is unbound, so whether the network is
/// large is unknown (a refusal does not need it).
fn can_suggest(p: &UsersPorts, user: Option<u64>) -> Result<Option<bool>, AdminError> {
    if !p.multisite || !p.identity.can(user, "promote_users", &[]) {
        return Ok(Some(false));
    }
    // Whether the network is large needs `SiteMembership`; the rest of the permission is decided without it.
    if let Some(membership) = &p.membership
        && membership
            .is_large_network_users()
            .map_err(|_| internal(p))?
    {
        return Ok(Some(false));
    }
    let allowed = p.identity.can(user, "manage_network_users", &[])
        || truthy(
            &p.hooks
                .apply_filters("autocomplete_users_for_site_admins", &[Value::Bool(false)])
                .map_err(|failure| failed(p, failure))?,
        );
    Ok(match (allowed, &p.membership) {
        (false, _) => Some(false),
        (true, None) => None,
        (true, Some(_)) => Some(true),
    })
}

/// `wp_admin_suggest_users( $args )`.
fn suggest_users(
    p: &UsersPorts,
    user: Option<u64>,
    term: &str,
    kind: &str,
    field: &str,
) -> Result<Suggestions, AdminError> {
    if can_suggest(p, user)? != Some(true) {
        return Ok(Suggestions::none());
    }
    // Asterisks are trimmed since wildcards are appended below: a term of only asterisks would match every user.
    let term = p.helpers.sanitize_text_field(term);
    let term = term.trim_matches('*');
    if term.is_empty() {
        return Ok(Suggestions::none());
    }
    let Some(queries) = &p.queries else {
        return Ok(Suggestions::missing("users"));
    };

    let search = kind == "search";
    let add = kind != "search";
    let field = if field == "user_email" {
        "user_email"
    } else {
        "user_login"
    };
    let text = |s: &str| PhpValue::Str(s.as_bytes().to_vec());
    let named = |entries: Vec<(&str, PhpValue)>| {
        PhpValue::Array(
            entries
                .into_iter()
                .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
                .collect(),
        )
    };
    let blog_users = |wanted: bool| -> Result<PhpValue, AdminError> {
        if !wanted {
            return Ok(PhpValue::Array(Vec::new()));
        }
        let ids = queries
            .get_users(&named(vec![
                (
                    "blog_id",
                    PhpValue::Int(i64::try_from(p.current_blog).unwrap_or(0)),
                ),
                ("fields", text("ID")),
            ]))
            .map_err(|_| internal(p))?;
        from_hook_value(&ids).map_err(|_| internal(p))
    };
    let include = blog_users(search)?;
    let exclude = blog_users(add)?;

    let found = queries
        .get_users(&named(vec![
            ("blog_id", PhpValue::Bool(false)),
            ("search", text(&format!("*{term}*"))),
            ("include", include),
            ("exclude", exclude),
            (
                "search_columns",
                PhpValue::Array(
                    ["user_login", "user_nicename", "user_email"]
                        .iter()
                        .enumerate()
                        .map(|(i, c)| (PhpKey::Int(i as i64), text(c)))
                        .collect(),
                ),
            ),
        ]))
        .map_err(|_| internal(p))?;
    let PhpValue::Array(found) = from_hook_value(&found).map_err(|_| internal(p))? else {
        return Ok(Suggestions::none());
    };

    let label = p.helpers.translate("%1$s (%2$s)");
    let users = found
        .iter()
        .map(|(_, row)| {
            let login = property(row, "user_login");
            let email = property(row, "user_email");
            Value::map([
                (
                    "label",
                    Value::from(
                        label
                            .replacen("%1$s", &login, 1)
                            .replacen("%2$s", &email, 1),
                    ),
                ),
                ("value", Value::from(property(row, field))),
            ])
        })
        .collect();
    Ok(Suggestions {
        users,
        unavailable: None,
    })
}

/// `$user->$name` of a user the query found: a property of the row, or of the `WP_User`'s `data`; as text.
fn property(row: &PhpValue, name: &str) -> String {
    let get = |value: &PhpValue, name: &str| -> Option<String> {
        match value {
            PhpValue::Object { properties, .. } => properties.iter().find_map(|(k, v)| {
                matches!(k, PhpKey::Str(k) if k == name.as_bytes()).then(|| php_text(v))
            }),
            PhpValue::Array(_) => array_get(value, name).map(php_text),
            _ => None,
        }
    };
    get(row, name)
        .or_else(|| {
            let data = match row {
                PhpValue::Object { properties, .. } => properties
                    .iter()
                    .find(|(k, _)| matches!(k, PhpKey::Str(k) if k == b"data"))
                    .map(|(_, v)| v),
                _ => None,
            };
            data.and_then(|data| get(data, name))
        })
        .unwrap_or_default()
}
