//! `POST ss-admin-api/v1/session` (operation `ss-admin-api/session-create`): signing in
//! (`WP_REST_Admin_Session_Controller::create_item()`, Ruling R3).
//!
//! In WordPress's order: the arguments are checked (`has_valid_params()`), then the origin
//! (`create_item_permissions_check()`), then the sign-in. Two ways in: a password (`username`, `password`) through
//! `Authentication::sign_on`; or, with neither, an application password WordPress's own `Authorization: Basic` check
//! authenticated, through `Authentication::application_password_session`. Either way the answer is the session body,
//! `next`, a JWT session `token` and its `expires`; a same-site sign-in also gets the carrier cookie.
//!
//! The JWT is the session: signing on never gives out WordPress's login cookies (`AUTH`, `SECURE_AUTH`,
//! `LOGGED_IN`). It asks `Authentication` for none (`cookies: false`), and sends none of the `set_cookies` lines an
//! `Authentication` answers anyway; the carrier cookie is the only cookie it sends. A WordPress login cookie would be
//! an ambient credential for every WordPress request (CSRF), and would sign the user in to wp-admin and the front end.

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::{AuthFailure, Credentials, SessionMethod, SignedIn};

use crate::errors::{checked, error, forbidden, internal, invalid_params, missing_params};
use crate::session::{caller, carrier_cookie, param, same_origin, same_site, session_body};
use crate::sign_in::sign_in_destination;
use crate::value::{rest_boolean, rest_integer};
use crate::{PortsFactory, ShellPorts};

/// The handler of `ss-admin-api/session-create`.
pub(crate) struct SessionCreate {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for SessionCreate {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = sign_on(&ports, call);
        checked(&ports, answer)
    }
}

/// The checked arguments of a sign-in.
struct Args {
    password: Option<(String, String)>,
    remember: bool,
    redirect_to: String,
    site: i64,
}

/// A sign-in's way in.
enum Way {
    Password { login: String, password: String },
    ApplicationPassword { uuid: String },
}

fn sign_on(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let app_password = ports.helpers.authenticated_app_password();
    let mut args = match check_args(ports, call, app_password.is_some()) {
        Ok(args) => args,
        Err(reply) => return Ok(reply),
    };
    if !same_origin(ports, call, true) {
        return Err(forbidden(
            ports,
            "Sorry, you are not allowed to sign in from this origin.",
        ));
    }
    let (Some(auth), Some(tokens)) = (&ports.auth, &ports.tokens) else {
        return Err(AdminError::Unavailable {
            area: "auth".into(),
        });
    };
    let same_site = same_site(ports, call);
    let way = match (args.password.take(), app_password, caller(call)) {
        (Some((login, password)), _, _) => Way::Password { login, password },
        (None, Some(uuid), Some(_)) => Way::ApplicationPassword { uuid },
        // An application password with no user is not a sign-in.
        (None, _, _) => return Ok(missing_params(ports, &["username", "password"])),
    };
    let (signed_in, method) = match way {
        Way::Password { login, password } => {
            let credentials = Credentials {
                login,
                password,
                remember: args.remember,
                secure: ports.helpers.is_ssl(),
                cookies: false,
            };
            let signed_in = auth.sign_on(&credentials).map_err(|f| failure(ports, f))?;
            (signed_in, SessionMethod::Password)
        }
        Way::ApplicationPassword { uuid } => {
            let user = caller(call).expect("matched above");
            let signed_in = auth
                .application_password_session(user, &uuid)
                .map_err(|f| failure(ports, f))?;
            (signed_in, SessionMethod::ApplicationPassword { uuid })
        }
    };
    let token = match tokens.issue(&signed_in, method) {
        Ok(token) => token,
        Err(_) => {
            // Nobody is signed in without a token: the session just begun ends, and no cookie is sent.
            let _ = auth.end_session(signed_in.user, &signed_in.session.verifier);
            return Err(internal(ports));
        }
    };
    ports.helpers.set_current_user(signed_in.user);
    match answer(ports, &signed_in, &token, &args) {
        Ok(body) => {
            if same_site {
                send_carrier_cookie(ports, &signed_in, &token, args.remember);
            }
            Ok(AdminReply::ok(body))
        }
        Err(error) => {
            // Nobody stays signed in when the answer fails: no orphaned session, no cookie.
            let _ = auth.end_session(signed_in.user, &signed_in.session.verifier);
            Err(error)
        }
    }
}

/// The signed-in answer: the session body, `next`, `token` and `expires`; a helper's failure fails it.
fn answer(
    ports: &ShellPorts,
    signed_in: &SignedIn,
    token: &str,
    args: &Args,
) -> Result<Value, AdminError> {
    let Value::Map(mut body) = session_body(ports, signed_in.user)? else {
        return Err(internal(ports));
    };
    body.insert(
        "next".to_owned(),
        sign_in_destination(ports, signed_in.user, &args.redirect_to, args.site)?,
    );
    body.insert("token".to_owned(), Value::from(token));
    body.insert(
        "expires".to_owned(),
        Value::Int(signed_in.session.expiration),
    );
    checked(ports, Ok(Value::Map(body)))
}

/// The carrier cookie, lasting as long as the session only when remembered (as WordPress's own login cookies do),
/// through PHP. Never `signed_in.set_cookies`: see the module docs.
fn send_carrier_cookie(ports: &ShellPorts, signed_in: &SignedIn, token: &str, remember: bool) {
    ports.cookies.set_cookie(&carrier_cookie(
        ports,
        token,
        remember.then_some(signed_in.session.expiration),
    ));
}

/// A failed sign-in: 401 with the failure's code and its message as text.
fn failure(ports: &ShellPorts, failure: AuthFailure) -> AdminError {
    let message = ports
        .helpers
        .strip_tags(&ports.helpers.html_entity_decode(&failure.message));
    error(&failure.code, message, 401)
}

/// The route's arguments, as `WP_REST_Request::has_valid_params()` checks them: `username` and `password` (required
/// unless an application password authenticated the request), `remember` (boolean, default false), `redirect_to`
/// (string, default empty) and `site` (integer from 0; on a network, a site that exists). A refused request's answer
/// is the error.
fn check_args(
    ports: &ShellPorts,
    call: &AdminCall,
    app_password: bool,
) -> Result<Args, AdminReply> {
    let present = |name: &str| param(call, name).filter(|v| **v != Value::Null);
    let (username, password) = (present("username"), present("password"));
    if !(app_password && username.is_none() && password.is_none()) {
        let missing: Vec<&str> = [("username", username), ("password", password)]
            .into_iter()
            .filter(|(_, v)| v.is_none())
            .map(|(name, _)| name)
            .collect();
        if !missing.is_empty() {
            return Err(missing_params(ports, &missing));
        }
    }
    let not_of_type = |name: &str, kind: &str| {
        ports
            .helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", name, 1)
            .replacen("%2$s", kind, 1)
    };
    let mut invalid: Vec<(&str, &str, String)> = Vec::new();
    let mut text = |name: &'static str, value: Option<&Value>| match value {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            invalid.push((name, "rest_invalid_type", not_of_type(name, "string")));
            None
        }
    };
    let username = text("username", username);
    let password = text("password", password);
    let redirect_to = text("redirect_to", present("redirect_to")).unwrap_or_default();
    let remember = match present("remember") {
        None => false,
        Some(value) => rest_boolean(value).unwrap_or_else(|| {
            invalid.push((
                "remember",
                "rest_invalid_type",
                not_of_type("remember", "boolean"),
            ));
            false
        }),
    };
    let site = match present("site") {
        None => 0,
        Some(value) => match rest_integer(value) {
            None => {
                invalid.push(("site", "rest_invalid_type", not_of_type("site", "integer")));
                0
            }
            Some(site) if site < 0 => {
                let why = ports
                    .helpers
                    .translate("%1$s must be greater than or equal to %2$d")
                    .replacen("%1$s", "site", 1)
                    .replacen("%2$d", "0", 1);
                invalid.push(("site", "rest_out_of_bounds", why));
                0
            }
            Some(site) => {
                if !site_exists(ports, site) {
                    let why = ports
                        .helpers
                        .translate("Invalid parameter(s): %s")
                        .replacen("%s", "site", 1);
                    invalid.push(("site", "rest_invalid_param", why));
                }
                site
            }
        },
    };
    if !invalid.is_empty() {
        return Err(invalid_params(ports, &invalid));
    }
    Ok(Args {
        password: username.zip(password),
        remember,
        redirect_to,
        site,
    })
}

/// `validate_site()`: 0, or on a network a site that exists.
fn site_exists(ports: &ShellPorts, site: i64) -> bool {
    site == 0
        || (ports.multisite
            && u64::try_from(site)
                .ok()
                .zip(ports.sites.as_ref())
                .is_some_and(|(id, sites)| sites.site(id).is_some()))
}
