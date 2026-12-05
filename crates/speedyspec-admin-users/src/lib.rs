#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! The People routes under `ss-admin-api/v1`, as plain Rust over ports: [`UsersPorts`] holds the area contracts (an
//! unbound area is `None` and its route answers as unavailable), the shell's WordPress helpers and hooks
//! ([`ShellHelpers`](speedyspec_admin_shell::ShellHelpers), [`ShellHooks`](speedyspec_admin_shell::ShellHooks)), the
//! write-side ports (`WriteScope`, `BulkActions`) and this crate's own small ports over PHP ([`ColorSchemes`],
//! [`ProfilePage`], [`PeopleHelpers`]).
//!
//! - [`users_registrar`] registers every route of the area (the reference's `WP_REST_Admin_Users_Controller`). The
//!   plain routes are answered here; the operations, routes whose own checks fire a hook, by [`users_operations`],
//!   for the runtime to register and bind.
//! - The permission checks are the controller's (`check_capability()`, `check_user_edit()`) and
//!   `_wp_admin_user_edit_refusal()`, in the reference's order; an unbound area answers 501 after them.
//!
//! Patterns: Ports and Adapters (every dependency is a port; the PHP adapters live in `speedyspec-admin-php`);
//! Service Locator, optional (the ports are resolved per request by the factory the registrar is given); Transaction
//! Script (one function per reference function: `wp_admin_save_user()`, `wp_admin_create_user()`,
//! `wp_admin_save_color_scheme()`, `wp_admin_dismiss_email_change()`, `wp_admin_change_roles()`,
//! `wp_admin_delete_users()`, `wp_admin_remove_users()`); Notification (a form's errors, and a route's refused
//! arguments, are collected and answered together, [`FormErrors`]); Strategy (each bulk action of the Users list);
//! Template Method (`WriteScope::run`, the fixed bracket around every write).

mod application_passwords;
mod authorize;
mod bulk;
mod color_scheme;
mod create_user;
mod delete;
mod email_change;
mod errors;
mod existing;
mod form;
mod generate_password;
mod list_path;
mod operations;
mod password_reset;
pub mod permissions;
mod ports;
mod remove;
mod save_user;
mod sessions;
mod suggest;
mod update_user;

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminRoute, PlainRouteHandler, Registrar, RouteHandler, RouteName,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_meta_contracts::MetaType;
use speedyspec_wp_users_contracts::{User, UserField};

pub use authorize::AuthorizeAnswer;
pub use bulk::{IdMap, absint_ids};
pub use errors::{FormError, FormErrors};
pub use form::{FormFields, user_field_names};
pub use operations::{
    USERS_ADD_EXISTING, USERS_APPLICATION_PASSWORDS, USERS_BULK, USERS_CREATE,
    USERS_EMAIL_CHANGE_DISMISS, USERS_PASSWORD_RESET, USERS_SESSIONS_DESTROY, USERS_SUGGEST,
    USERS_UPDATE, users_operations,
};
pub use ports::{ColorSchemes, FormFilter, FormHooks, PeopleHelpers, ProfilePage, UsersPorts};

/// Builds the ports for one call (they are resolved per request: what is bound can change between requests).
pub type UsersPortsFactory = Rc<dyn Fn() -> UsersPorts>;

/// The plain `users/generate-password` route's name.
pub const USERS_GENERATE_PASSWORD: &str = "ss-admin-api/users-generate-password";
/// The plain `users/me/color-scheme` route's name.
pub const USERS_COLOR_SCHEME: &str = "ss-admin-api/users-color-scheme";
/// The plain `users/delete` route's name.
pub const USERS_DELETE: &str = "ss-admin-api/users-delete";
/// The plain `users/remove` route's name.
pub const USERS_REMOVE: &str = "ss-admin-api/users-remove";
/// The plain `application-passwords/authorize` route's name.
pub const APPLICATION_PASSWORDS_AUTHORIZE: &str = "ss-admin-api/application-passwords-authorize";

/// A user's route parameter.
const ID: &str = "(?P<id>[\\d]+)";

/// The users routes, registered at the start of every request.
pub fn users_registrar(ports: UsersPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        let plain =
            |name: &str, route: &str, method: RestMethod, handler: Rc<dyn PlainRouteHandler>| {
                AdminRoute {
                    name: route_name(name),
                    route: route.to_owned(),
                    methods: vec![method],
                    handler: RouteHandler::Plain(handler),
                    capability: None,
                    hooks: Vec::new(),
                }
            };
        let operation = |name: &str, route: &str, method: RestMethod, hooks: &[&str]| AdminRoute {
            name: route_name(name),
            route: route.to_owned(),
            methods: vec![method],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
        };
        const EDIT_ANY: &str = "enable_edit_any_user_configuration";
        let id = |rest: &str| format!("/users/{ID}{rest}");
        for route in [
            operation(
                USERS_CREATE,
                "/users",
                RestMethod::Post,
                &[
                    "user_contactmethods",
                    "check_passwords",
                    "illegal_user_logins",
                    "user_profile_update_errors",
                    "edit_user_created_user",
                    "pre_user_login",
                    "wpmu_signup_user_notification_email",
                    "wpmu_signup_user_notification",
                    "wpmu_welcome_user_notification",
                ],
            ),
            operation(
                USERS_BULK,
                "/users/bulk",
                RestMethod::Post,
                &["handle_bulk_actions-users"],
            ),
            plain(
                USERS_DELETE,
                "/users/delete",
                RestMethod::Post,
                Rc::new(delete::UsersDelete {
                    ports: ports.clone(),
                }),
            ),
            plain(
                USERS_REMOVE,
                "/users/remove",
                RestMethod::Post,
                Rc::new(remove::UsersRemove {
                    ports: ports.clone(),
                }),
            ),
            operation(
                USERS_ADD_EXISTING,
                "/users/existing",
                RestMethod::Post,
                &["invite_user", "invited_user_email"],
            ),
            operation(
                USERS_SUGGEST,
                "/users/suggest",
                RestMethod::Get,
                &["autocomplete_users_for_site_admins"],
            ),
            plain(
                USERS_GENERATE_PASSWORD,
                "/users/generate-password",
                RestMethod::Get,
                Rc::new(generate_password::GeneratePassword {
                    ports: ports.clone(),
                }),
            ),
            operation(
                USERS_UPDATE,
                &id(""),
                RestMethod::Post,
                &[
                    EDIT_ANY,
                    "user_contactmethods",
                    "new_user_email_content",
                    "check_passwords",
                    "illegal_user_logins",
                    "user_profile_update_errors",
                ],
            ),
            operation(
                USERS_SESSIONS_DESTROY,
                &id("/sessions"),
                RestMethod::Delete,
                &[EDIT_ANY],
            ),
            operation(
                USERS_PASSWORD_RESET,
                &id("/password-reset"),
                RestMethod::Post,
                &[EDIT_ANY],
            ),
            operation(
                USERS_APPLICATION_PASSWORDS,
                &id("/application-passwords"),
                RestMethod::Get,
                &[EDIT_ANY],
            ),
            operation(
                USERS_EMAIL_CHANGE_DISMISS,
                "/users/me/email-change",
                RestMethod::Delete,
                &[EDIT_ANY],
            ),
            plain(
                USERS_COLOR_SCHEME,
                "/users/me/color-scheme",
                RestMethod::Post,
                Rc::new(color_scheme::ColorScheme {
                    ports: ports.clone(),
                }),
            ),
            plain(
                APPLICATION_PASSWORDS_AUTHORIZE,
                "/application-passwords/authorize",
                RestMethod::Post,
                Rc::new(authorize::Authorize {
                    ports: ports.clone(),
                }),
            ),
        ] {
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

fn route_name(name: &str) -> RouteName {
    RouteName::new(name).expect("the users route names are valid")
}

/// A request parameter, from the body, else the query.
pub(crate) fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    call.body.get(name).or_else(|| call.query.get(name))
}

/// `rest_is_object( $value )`: an object (a map), any array (a list), or the empty string; null is not given.
pub(crate) fn is_object(value: &Value) -> bool {
    match value {
        Value::Null | Value::Map(_) | Value::List(_) => true,
        Value::String(s) => s.is_empty(),
        _ => false,
    }
}

/// `get_option( 'blogname' )`, as stored (escaped by `sanitize_option()`): empty when it cannot be read.
pub(crate) fn blogname(p: &UsersPorts) -> String {
    p.options
        .get_option("blogname", None)
        .ok()
        .and_then(|v| speedyspec_php_serialize::from_hook_value(&v).ok())
        .map(|v| php_text(&v))
        .unwrap_or_default()
}

/// PHP's `(string)` of a stored meta value, as `'admin-color-' . $previous` concatenates it.
pub(crate) fn php_text(value: &PhpValue) -> String {
    match value {
        PhpValue::Str(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        PhpValue::Int(n) => n.to_string(),
        PhpValue::Bool(true) => "1".to_owned(),
        PhpValue::Float(f) => f.to_string(),
        PhpValue::Array(_) => "Array".to_owned(),
        _ => String::new(),
    }
}

/// The `user` meta type.
pub(crate) fn user_meta_type() -> MetaType {
    MetaType::new("user").expect("the user meta type has a name")
}

/// The route's user, `(int) $request['id']`: the pattern lets only digits through; anything else is `0`.
pub(crate) fn route_id(call: &AdminCall) -> i64 {
    match call.path_params.get("id") {
        Some(Value::Int(id)) => *id,
        Some(Value::String(id)) => id.parse().unwrap_or(0),
        _ => 0,
    }
}

/// `get_userdata( $id )` inside a write: the users area unbound answers 501 `users`, its failure
/// `user_write_failed`.
pub(crate) fn user_by_id(p: &UsersPorts, id: i64) -> Result<Option<User>, AdminError> {
    let Some(users) = &p.users else {
        return Err(errors::unavailable("users"));
    };
    if id <= 0 {
        return Ok(None);
    }
    users
        .user_by(UserField::Id, id.to_string().as_bytes())
        .map_err(|_| errors::write_failed(p))
}

/// `$user->display_name`, as text.
pub(crate) fn display_name(user: &User) -> String {
    String::from_utf8_lossy(&user.display_name).into_owned()
}
