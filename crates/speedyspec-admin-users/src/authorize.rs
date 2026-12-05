//! `POST ss-admin-api/v1/application-passwords/authorize` (`authorize_application()`,
//! `wp_admin_authorize_application()`): approves or rejects an Authorize Application request for the signed-in user,
//! as `authorize-application.php` does, and answers where to go.
//!
//! What is the port's and what is the route's: `wp_is_authorize_application_password_request_valid()` (the success
//! and reject URLs' checks, their `wp_authorize_application_redirect_url_invalid_protocols` filter, the application
//! ID's check and the `wp_authorize_application_password_request_errors` action) is
//! `ApplicationPasswords::validate_authorize`, because its hooks fire inside it; so are `create_new_application_password()`
//! and `chunk_password()`. The route keeps the controller's order (arguments, signed in, available, the
//! `create_app_password` check), `wp_admin_authorize_application()`'s steps (the first error as 400, the reject's
//! location, the capability checked again, the success URL's query) and the admin redirect.
//!
//! The new password exists only in the answer: [`AuthorizeAnswer`] holds it as `Redacted` and its `Debug` hides
//! everything that carries it; [`AuthorizeAnswer::to_value`] is the one place it is exposed. A plain route: it fires
//! no hook itself.

use std::fmt;

use speedyspec_admin::redirect_target;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::{AuthorizeRequest, Redacted, UserId};

use crate::application_passwords::AREA;
use crate::errors::{
    checked, internal, invalid_type, missing_params, run_write, unavailable, wp_error, write_failed,
};
use crate::permissions::check_capability;
use crate::{UsersPorts, UsersPortsFactory, param, user_by_id};

/// What an Authorize Application request leads to (`wp_admin_authorize_application()`'s answer, with the route's
/// `redirect`): a `location` to load, a `redirect` in the admin, or neither and the new password to show once.
#[derive(Clone, PartialEq, Eq)]
pub struct AuthorizeAnswer {
    /// The success URL with `site_url`, `user_login` and `password`, the reject URL, or the admin.
    pub location: Option<String>,
    /// A target in the admin instead of `location` (`wp_admin_redirect_target()`); `""` is the Dashboard.
    pub redirect: Option<String>,
    /// The new password, approved only.
    pub password: Option<Redacted>,
    /// The new password in chunks, for display.
    pub chunked: Option<String>,
}

impl AuthorizeAnswer {
    /// The answer's body, `{location, redirect, password, chunked}` with nulls: the only place the password is
    /// exposed.
    pub fn to_value(&self) -> Value {
        let text = |value: &Option<String>| value.as_deref().map_or(Value::Null, Value::from);
        let password = self.password.as_ref().map_or(Value::Null, |password| {
            Value::from(String::from_utf8_lossy(password.expose()).into_owned())
        });
        Value::map([
            ("location", text(&self.location)),
            ("redirect", text(&self.redirect)),
            ("password", password),
            ("chunked", text(&self.chunked)),
        ])
    }
}

/// Redacts the password and, when there is one, everything that carries it (the success URL's query, the chunks).
impl fmt::Debug for AuthorizeAnswer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let secret = self.password.is_some();
        let shown = |value: &Option<String>| match value {
            Some(_) if secret => Some("(redacted)".to_owned()),
            other => other.clone(),
        };
        f.debug_struct("AuthorizeAnswer")
            .field("location", &shown(&self.location))
            .field("redirect", &shown(&self.redirect))
            .field("password", &self.password)
            .field("chunked", &shown(&self.chunked))
            .finish()
    }
}

/// The handler of `ss-admin-api/application-passwords-authorize`.
pub(crate) struct Authorize {
    pub ports: UsersPortsFactory,
}

impl PlainRouteHandler for Authorize {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        // The arguments are checked before the permission, as `WP_REST_Server` does.
        let approve = match param(call, "approve") {
            None | Some(Value::Null) => return Ok(missing_params(&p, &["approve"])),
            Some(value) => match rest_boolean(value) {
                Some(approve) => approve,
                None => return Ok(invalid_type(&p, "approve", "boolean")),
            },
        };
        let mut fields = Vec::with_capacity(4);
        for name in ["app_name", "app_id", "success_url", "reject_url"] {
            match param(call, name) {
                None | Some(Value::Null) => fields.push(String::new()),
                Some(Value::String(text)) => fields.push(text.clone()),
                Some(_) => return Ok(invalid_type(&p, name, "string")),
            }
        }
        let [app_name, app_id, success_url, reject_url] =
            <[String; 4]>::try_from(fields).expect("four fields");
        let request = AuthorizeRequest {
            app_name,
            app_id,
            success_url,
            reject_url,
        };
        let answer = authorize(&p, call.user, &request, approve);
        checked(&p, answer.map(|answer| AdminReply::ok(answer.to_value())))
    }
}

/// `rest_is_boolean()` then `rest_sanitize_boolean()`: a boolean, `0`, `1`, or `"true"`, `"false"`, `"1"`, `"0"` in
/// any case; anything else is not a boolean.
fn rest_boolean(value: &Value) -> Option<bool> {
    match value {
        Value::Bool(b) => Some(*b),
        Value::Int(0) => Some(false),
        Value::Int(1) => Some(true),
        Value::String(text) => match text.to_ascii_lowercase().as_str() {
            "true" | "1" => Some(true),
            "false" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

/// `authorize_application_permissions_check()`, then `wp_admin_authorize_application()` inside the write scope
/// ([`run_write`]), then a location in the admin made a `redirect` (`wp_admin_redirect_target( $location,
/// admin_url() )`). `ApplicationPasswords` unbound answers 501 `application-passwords` once signed in.
fn authorize(
    p: &UsersPorts,
    user: Option<u64>,
    request: &AuthorizeRequest,
    approve: bool,
) -> Result<AuthorizeAnswer, AdminError> {
    check_capability(p, user, "exist", "")?;
    let Some(passwords) = p.app_passwords.clone() else {
        return Err(unavailable(AREA));
    };
    let current = UserId(user.and_then(|u| i64::try_from(u).ok()).unwrap_or(0));
    if !passwords
        .available_for_user(current)
        .map_err(|_| internal(p))?
    {
        let message = if passwords.available().map_err(|_| internal(p))? {
            "Application passwords are not available for your account. Please contact the site administrator for assistance."
        } else {
            "Application passwords are not available."
        };
        return Err(error(
            "application_passwords_disabled",
            p.helpers.translate(message),
            501,
        ));
    }
    if approve && !may_create(p, user, current) {
        return Err(cannot_create(p));
    }

    let mut answer = None;
    run_write(p, &mut || {
        answer = Some(authorize_application(p, current, request, approve)?);
        Ok(Value::Bool(true))
    })?;
    let mut answer = answer.ok_or_else(|| internal(p))?;

    let admin = p.helpers.admin_url();
    if let Some(location) = answer.location.take() {
        if location.starts_with(&admin) {
            let target = redirect_target(&location, &admin, p.helpers.as_ref());
            answer.redirect = target.redirect;
            answer.location = target.location;
        } else {
            answer.location = Some(location);
        }
    }
    Ok(answer)
}

/// `wp_admin_authorize_application( $request, $approve )` for the current user `user`:
///
/// - `wp_is_authorize_application_password_request_valid()`: its first error, 400, and nothing is created;
/// - a reject goes to the reject URL, or `admin_url()`;
/// - an approve checks `create_app_password` again, creates the password (its `WP_Error` as the route's), and goes to
///   the success URL with `site_url`, `user_login` and `password` (each `urlencode()`d) when there is one.
pub(crate) fn authorize_application(
    p: &UsersPorts,
    user: UserId,
    request: &AuthorizeRequest,
    approve: bool,
) -> Result<AuthorizeAnswer, AdminError> {
    let Some(passwords) = p.app_passwords.clone() else {
        return Err(unavailable(AREA));
    };
    let errors = passwords
        .validate_authorize(request, user)
        .map_err(|_| write_failed(p))?;
    if let Some(first) = errors.into_iter().next() {
        return Err(AdminError::Handler {
            code: first.code,
            message: first.message,
            status: 400,
        });
    }

    if !approve {
        let location = if request.reject_url.is_empty() {
            p.helpers.admin_url()
        } else {
            request.reject_url.clone()
        };
        return Ok(AuthorizeAnswer {
            location: Some(location),
            redirect: None,
            password: None,
            chunked: None,
        });
    }

    let caller = u64::try_from(user.0).ok();
    if !may_create(p, caller, user) {
        return Err(cannot_create(p));
    }
    // The login is read before anything is created, so a missing users area creates nothing.
    let login = if request.success_url.is_empty() {
        None
    } else {
        let Some(found) = user_by_id(p, user.0)? else {
            return Err(internal(p));
        };
        Some(String::from_utf8_lossy(&found.login).into_owned())
    };

    let created = passwords
        .create(user, &request.app_name, &request.app_id)
        .map_err(|_| write_failed(p))?
        .map_err(wp_error)?;
    let password = created.password;
    let plain = String::from_utf8_lossy(password.expose()).into_owned();

    let location = login.map(|login| {
        let mut url = request.success_url.clone();
        for (key, value) in [
            ("site_url", p.people.site_url()),
            ("user_login", login),
            ("password", plain.clone()),
        ] {
            url = p.helpers.add_query_arg(key, &urlencode(&value), &url);
        }
        url
    });
    let chunked = passwords.chunk(&password);
    Ok(AuthorizeAnswer {
        location,
        redirect: None,
        password: Some(password),
        chunked: Some(chunked),
    })
}

/// `current_user_can( 'create_app_password', $user_id )`.
fn may_create(p: &UsersPorts, caller: Option<u64>, user: UserId) -> bool {
    p.identity
        .can(caller, "create_app_password", &[Value::Int(user.0)])
}

/// `rest_cannot_create_application_passwords`, 403.
fn cannot_create(p: &UsersPorts) -> AdminError {
    error(
        "rest_cannot_create_application_passwords",
        p.helpers
            .translate("Sorry, you are not allowed to create application passwords for this user."),
        403,
    )
}

/// PHP's `urlencode()`: letters, digits, `-`, `_` and `.` kept, a space as `+`, every other byte as `%XX`.
fn urlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(byte as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}
