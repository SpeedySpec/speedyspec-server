//! `ss-admin-api/v1/session` (`WP_REST_Admin_Session_Controller`): who is signed in (`GET`), signing out (`DELETE`),
//! and the request checks and session body signing in (`POST`, [`crate::sign_on`]) shares.
//!
//! Sessions are JWT session tokens for both password and application-password sign-ins (Ruling R3): the admin sends
//! one as `Authorization: Bearer`, and same-site sign-ins also get it in an `HttpOnly` carrier cookie
//! (`ss_admin_session_{COOKIEHASH}`) that only the gate reads. Every cookie goes through [`ResponseCookies`]
//! (P12).
//!
//! [`ResponseCookies`]: crate::ResponseCookies

use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, PlainRouteHandler, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_users_contracts::{UserField, UserId};

use crate::errors::{checked, internal, not_logged_in};
use crate::{PortsFactory, ShellPorts, page_components};

/// The carrier cookie's name: `ss_admin_session_{COOKIEHASH}`.
pub fn carrier_cookie_name(ports: &ShellPorts) -> String {
    carrier_cookie_name_for(&ports.helpers.cookie_hash())
}

/// The carrier cookie's name for the site's `COOKIEHASH`.
pub fn carrier_cookie_name_for(cookie_hash: &str) -> String {
    format!("ss_admin_session_{cookie_hash}")
}

/// The carrier cookie for `token`. As WordPress's auth cookies: with `expires` (a remembered sign-in, a Unix
/// timestamp) it lasts until then; without, it is a session cookie.
pub(crate) fn carrier_cookie(ports: &ShellPorts, token: &str, expires: Option<i64>) -> String {
    let mut line = format!(
        "{}={token}; Path={}",
        carrier_cookie_name(ports),
        ports.helpers.cookie_path(),
    );
    if let Some(expires) = expires {
        line.push_str(&format!("; Expires={}", http_date(expires)));
    }
    line.push_str("; HttpOnly");
    if ports.helpers.is_ssl() {
        line.push_str("; Secure");
    }
    line.push_str("; SameSite=Lax");
    line
}

/// The carrier cookie, expired.
fn expired_carrier_cookie(ports: &ShellPorts) -> String {
    let mut line = format!(
        "{}=deleted; Path={}; Expires={}; Max-Age=0; HttpOnly",
        carrier_cookie_name(ports),
        ports.helpers.cookie_path(),
        http_date(0),
    );
    if ports.helpers.is_ssl() {
        line.push_str("; Secure");
    }
    line.push_str("; SameSite=Lax");
    line
}

/// `timestamp` as an HTTP date (`Thu, 01 Jan 1970 00:00:00 GMT`).
pub(crate) fn http_date(timestamp: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = timestamp.div_euclid(86_400);
    let secs = timestamp.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[(month - 1) as usize],
        secs / 3600,
        secs / 60 % 60,
        secs % 60,
    )
}

/// A request parameter as `WP_REST_Request` reads it: the body, then the query.
pub(crate) fn param<'a>(call: &'a AdminCall, name: &str) -> Option<&'a Value> {
    call.body.get(name).or_else(|| call.query.get(name))
}

/// `is_same_origin_request()`: not JSONP; an `Origin`, when sent, allowed by `is_allowed_http_origin()`; a
/// `Sec-Fetch-Site`, when sent, `same-origin` or `none`. `cross_ok` widens it for an `Origin` on the admin allow list,
/// which may then be `same-site` or `cross-site` too.
pub(crate) fn same_origin(ports: &ShellPorts, call: &AdminCall, cross_ok: bool) -> bool {
    if param(call, "_jsonp").is_some() {
        return false;
    }
    let origin = call.header("origin");
    if let Some(origin) = origin
        && (origin.is_empty() || !ports.helpers.is_allowed_http_origin(origin))
    {
        return false;
    }
    let admin_origin = cross_ok && origin.is_some_and(|o| ports.helpers.is_admin_origin(o));
    if let Some(fetch_site) = call.header("sec_fetch_site") {
        let fetch_site = fetch_site.trim().to_ascii_lowercase();
        let allowed: &[&str] = if admin_origin {
            &["same-origin", "none", "same-site", "cross-site"]
        } else {
            &["same-origin", "none"]
        };
        if !allowed.contains(&fetch_site.as_str()) {
            return false;
        }
    }
    true
}

/// Whether a sign-in's request is same-site, so it may be given cookies: no `Origin`, or one whose host is the site's
/// host or a subdomain of it (or the site's a subdomain of it). Anything else, sibling subdomains included, is
/// treated as cross-site and gets no cookies.
pub(crate) fn same_site(ports: &ShellPorts, call: &AdminCall) -> bool {
    let Some(origin) = call.header("origin") else {
        return true;
    };
    let (Some(origin), Some(site)) = (host_of(origin), host_of(&ports.helpers.home_url(""))) else {
        return false;
    };
    origin == site || origin.ends_with(&format!(".{site}")) || site.ends_with(&format!(".{origin}"))
}

/// The lower-case host of an absolute `http(s)` URL.
fn host_of(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.contains('@') {
        return None;
    }
    let host = match authority.strip_prefix('[') {
        Some(v6) => v6.split(']').next()?,
        None => authority.split(':').next()?,
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The user's display name (the `wp_users` row, through [`Users`](speedyspec_wp_users_contracts::Users)) and avatar
/// URL (through [`UserProfiles`](speedyspec_wp_users_contracts::UserProfiles)). A field whose port is unbound is
/// `""`, and `users` is unavailable.
pub(crate) fn name_and_avatar(
    ports: &ShellPorts,
    user: UserId,
    unavailable: &mut Vec<&'static str>,
) -> Result<(String, String), AdminError> {
    let mut users_unavailable = || {
        if !unavailable.contains(&"users") {
            unavailable.push("users");
        }
    };
    let name = match &ports.users {
        Some(users) => users
            .user_by(UserField::Id, user.0.to_string().as_bytes())
            .map_err(|_| internal(ports))?
            .map(|found| String::from_utf8_lossy(&found.display_name).into_owned())
            .unwrap_or_default(),
        None => {
            users_unavailable();
            String::new()
        }
    };
    let avatar = match &ports.profiles {
        Some(profiles) => profiles.avatar_url(user).map_err(|_| internal(ports))?,
        None => {
            users_unavailable();
            String::new()
        }
    };
    Ok((name, avatar))
}

/// The session body: `{user: {id, name, avatar}, nonce, components}`, with `unavailable` naming `users` or
/// `nonces` when they are unbound (their fields are then `""` and `null`).
pub(crate) fn session_body(ports: &ShellPorts, user: UserId) -> Result<Value, AdminError> {
    let mut unavailable = Vec::new();
    let (name, avatar) = name_and_avatar(ports, user, &mut unavailable)?;
    let nonce = match &ports.nonces {
        Some(nonces) => Value::from(nonces.create("wp_rest")),
        None => {
            unavailable.push("nonces");
            Value::Null
        }
    };
    let body = Value::map([
        (
            "user",
            Value::map([
                ("id", Value::Int(user.0)),
                ("name", Value::from(name)),
                ("avatar", Value::from(avatar)),
            ]),
        ),
        ("nonce", nonce),
        (
            "components",
            Value::List(
                page_components(ports, user)
                    .into_iter()
                    .map(Value::from)
                    .collect(),
            ),
        ),
    ]);
    Ok(if unavailable.is_empty() {
        body
    } else {
        with_unavailable(body, &unavailable)
    })
}

/// The caller's user, when signed in.
pub(crate) fn caller(call: &AdminCall) -> Option<UserId> {
    call.user
        .and_then(|u| i64::try_from(u).ok())
        .filter(|u| *u > 0)
        .map(UserId)
}

/// The bearer token of `Authorization: Bearer <token>`.
fn bearer(call: &AdminCall) -> Option<&str> {
    let header = call.header("authorization")?.trim();
    let (scheme, token) = header.split_once([' ', '\t'])?;
    scheme
        .eq_ignore_ascii_case("bearer")
        .then(|| token.trim())
        .filter(|t| !t.is_empty())
}

/// `GET` and `DELETE ss-admin-api/v1/session`.
pub(crate) struct SessionRoute {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for SessionRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = match call.method {
            RestMethod::Delete => sign_out(&ports, call),
            _ => current(&ports, call),
        };
        checked(&ports, answer)
    }
}

/// `GET`: the session of the bearer's or the cookie's user. A signed-out, same-origin request with a valid
/// `logged_in` cookie is identified from the cookie alone (a reloaded page has the cookie but no nonce yet).
fn current(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let mut user = caller(call);
    if user.is_none()
        && same_origin(ports, call, false)
        && let Some(auth) = &ports.auth
        && let Some(cookie) = ports.helpers.request_cookie(&auth.logged_in_cookie_name())
        && let Some(found) = auth.validate_logged_in(&cookie).filter(|u| u.0 > 0)
    {
        ports.helpers.set_current_user(found);
        user = Some(found);
    }
    let Some(user) = user else {
        return Err(not_logged_in(ports));
    };
    Ok(AdminReply::ok(session_body(ports, user)?))
}

/// `DELETE`: ends every session the request carries — the bearer's, the carrier cookie's (same-origin only), and
/// the WordPress cookie session (`wp_logout()`) of a cookie-authenticated caller or of a bearer caller whose request
/// also carries WordPress's cookie — and expires their cookies. 204.
fn sign_out(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    // WordPress's permission check comes first: a request with no session of any kind is signed out, whether or not
    // the auth area is bound.
    if caller(call).is_none()
        && bearer(call).is_none()
        && ports
            .helpers
            .request_cookie(&carrier_cookie_name(ports))
            .is_none()
    {
        return Err(not_logged_in(ports));
    }
    let Some(auth) = &ports.auth else {
        return Err(AdminError::Unavailable {
            area: "auth".into(),
        });
    };
    let verify = |token: &str| ports.tokens.as_ref().and_then(|t| t.verify(token).ok());
    let mut ended: Vec<(UserId, String)> = Vec::new();
    let mut cookies: Vec<String> = Vec::new();
    let bearer = bearer(call).and_then(verify);
    if let Some(claims) = &bearer {
        ended.push((claims.user, claims.session.clone()));
    }
    let carrier = ports.helpers.request_cookie(&carrier_cookie_name(ports));
    if carrier.is_some() && (bearer.is_some() || same_origin(ports, call, false)) {
        if let Some(claims) = carrier.as_deref().and_then(verify) {
            ended.push((claims.user, claims.session));
        }
        cookies.push(expired_carrier_cookie(ports));
    }
    let user = caller(call);
    let by_bearer = bearer.as_ref().is_some_and(|c| Some(c.user) == user);
    let cookie_user = if by_bearer {
        // The bearer vouches for the request; the cookie's own session ends with it.
        ports
            .helpers
            .request_cookie(&auth.logged_in_cookie_name())
            .and_then(|cookie| auth.validate_logged_in(&cookie))
            .filter(|u| u.0 > 0)
    } else {
        user
    };
    if let Some(user) = cookie_user {
        cookies.extend(auth.log_out(user).map_err(|_| internal(ports))?);
    } else if ended.is_empty() {
        return Err(not_logged_in(ports));
    }
    ended.dedup();
    for (user, session) in ended {
        auth.end_session(user, &session)
            .map_err(|_| internal(ports))?;
    }
    for line in &cookies {
        ports.cookies.set_cookie(line);
    }
    Ok(AdminReply {
        status: 204,
        body: Value::Null,
        headers: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::http_date;

    #[test]
    fn http_dates() {
        assert_eq!(http_date(0), "Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(http_date(1_800_086_400), "Sat, 16 Jan 2027 08:00:00 GMT");
        assert_eq!(http_date(951_782_400), "Tue, 29 Feb 2000 00:00:00 GMT");
    }
}
