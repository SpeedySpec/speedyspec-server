//! The admin API's live transports at the PHP edge: the handshake the server makes before it upgrades a connection,
//! and the check made before each call of a frame after the first.
//!
//! Patterns: Adapter ([`SessionLiveGuard`] adapts the users contracts' [`SessionTokens`] and [`Authentication`] to
//! the live contracts' [`LiveGuard`]; [`AdminHandshake`] adapts the admin origin allow list to
//! [`LiveHandshake`]); Ports and Adapters (both depend inward on contracts, and resolve their ports from the
//! container when asked, so an unbound port fails closed).
//!
//! Nothing here is PHP-visible: no function, class or stub is added.

use std::rc::Rc;

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::{AdminCall, AdminOrigins, AdminReply};
use speedyspec_container::Container;
use speedyspec_live_contracts::{LiveCredential, LiveGuard};
use speedyspec_operation_contracts::Value;
use speedyspec_runtime_contract::live::{LIVE_ACCEPT_HEADER, LIVE_PROTOCOLS_HEADER, SUBPROTOCOL};
use speedyspec_transport_live::LiveHandshake;
use speedyspec_wp_users_contracts::{
    AUTHENTICATION, Authentication, SESSION_TOKENS, SessionTokens, UserId,
};

use crate::wp;

/// The code a refused handshake origin answers.
const ORIGIN_CODE: &str = "ss_admin_live_origin";
/// The code a handshake without the app protocol answers.
const PROTOCOL_CODE: &str = "ss_admin_live_protocol";
/// The code a session that no longer holds answers.
const SESSION_CODE: &str = "ss_admin_invalid_session";
/// WordPress's default for `rest_get_max_batch_size`.
const DEFAULT_MAX_BATCH: usize = 25;

/// `rest_get_max_batch_size()`: how many requests a batch may hold, [`DEFAULT_MAX_BATCH`] when WordPress cannot say.
pub fn wordpress_max_batch() -> usize {
    let size = wp::call("rest_get_max_batch_size", &[])
        .map_or(DEFAULT_MAX_BATCH as i64, |v| wp::php_int(&v));
    usize::try_from(size)
        .ok()
        .filter(|size| *size > 0)
        .unwrap_or(DEFAULT_MAX_BATCH)
}

/// Re-checks a frame's credential through the users contracts. Fails closed: with `Authentication` or
/// `SessionTokens` unbound (or unbuildable) every credential but none is refused.
pub struct SessionLiveGuard {
    container: Rc<Container>,
}

impl SessionLiveGuard {
    /// A guard resolving its ports from `container` on each check.
    pub fn new(container: Rc<Container>) -> Self {
        SessionLiveGuard { container }
    }

    fn authentication(&self) -> Option<Rc<dyn Authentication>> {
        optional_port::<dyn Authentication>(&self.container, AUTHENTICATION)
            .ok()
            .flatten()
    }

    fn tokens(&self) -> Option<Rc<dyn SessionTokens>> {
        optional_port::<dyn SessionTokens>(&self.container, SESSION_TOKENS)
            .ok()
            .flatten()
    }

    /// Whether `credential` still names `user`.
    fn names(&self, credential: &LiveCredential, user: u64) -> Option<bool> {
        match credential {
            LiveCredential::Bearer(token) => {
                let claims = self.tokens()?.verify(token).ok()?;
                let active = self
                    .authentication()?
                    .session_active(claims.user, &claims.session)
                    .ok()?;
                Some(active && claims.user == as_user(user))
            }
            LiveCredential::Cookie(header) => {
                let authentication = self.authentication()?;
                let value = cookie_value(header, &authentication.logged_in_cookie_name());
                let named = value.and_then(|value| authentication.validate_logged_in(&value));
                Some(named == Some(as_user(user)))
            }
            // `Authentication::application_password_session` creates a session, so it cannot ask whether the
            // presented application password still names the user without sign-in side effects. WordPress
            // authenticates every frame's own request by that password (`wp_validate_application_password()`), and a
            // password that no longer works leaves the frame without a user: the frame's user is the check.
            // Within one batch a revoked application password is therefore caught only at the next frame, not
            // between its calls.
            LiveCredential::Basic(_) => Some(true),
            // A frame with a user and no credential has nothing that names it.
            LiveCredential::None => Some(false),
        }
    }
}

fn as_user(user: u64) -> UserId {
    UserId(i64::try_from(user).unwrap_or(-1))
}

impl LiveGuard for SessionLiveGuard {
    fn recheck(&self, credential: &LiveCredential, user: Option<u64>) -> Result<(), (u16, String)> {
        let refused = || (401, SESSION_CODE.to_owned());
        let Some(user) = user else {
            // A signed-out frame has no session to lose, whatever unrelated cookies it carries: it stays signed out.
            return Ok(());
        };
        match self.names(credential, user) {
            Some(true) => Ok(()),
            _ => Err(refused()),
        }
    }
}

/// The value of cookie `name` in a `Cookie` header, percent-decoded, and `+` read as a space, as PHP fills `$_COOKIE`.
fn cookie_value(header: &str, name: &str) -> Option<String> {
    header.split(';').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key.trim() == name).then(|| percent_decode(value.trim()))
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (
            bytes[i],
            bytes.get(i + 1).copied(),
            bytes.get(i + 2).copied(),
        ) {
            (b'%', Some(a), Some(b)) if hex(a).is_some() && hex(b).is_some() => {
                out.push((hex(a).unwrap_or(0) * 16 + hex(b).unwrap_or(0)) as u8);
                i += 3;
            }
            // PHP's `php_url_decode()` reads `+` as a space (`setcookie()` writes a space as `+`).
            (b'+', ..) => {
                out.push(b' ');
                i += 1;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Answers the handshake `GET /live`. The request has already passed WordPress's REST authentication (a refused
/// credential never gets here), so this checks the origin and the protocol and answers who is connecting.
pub struct AdminHandshake {
    origins: Rc<AdminOrigins>,
    site_origin: Rc<dyn Fn() -> String>,
    max_batch: Rc<dyn Fn() -> usize>,
}

impl AdminHandshake {
    /// A handshake allowing the site's own origin and the admin origin allow list; `maxBatch` is
    /// [`wordpress_max_batch`].
    pub fn new(origins: Rc<AdminOrigins>, site_origin: Rc<dyn Fn() -> String>) -> Self {
        AdminHandshake {
            origins,
            site_origin,
            max_batch: Rc::new(wordpress_max_batch),
        }
    }

    /// This handshake announcing `max_batch` instead of WordPress's.
    pub fn with_max_batch(mut self, max_batch: Rc<dyn Fn() -> usize>) -> Self {
        self.max_batch = max_batch;
        self
    }

    fn origin_allowed(&self, origin: &str) -> bool {
        let site = (self.site_origin)();
        origin
            .trim_end_matches('/')
            .eq_ignore_ascii_case(site.trim_end_matches('/'))
            || self.origins.allows(origin)
    }
}

fn refusal(status: u16, code: &str, message: &str) -> AdminReply {
    AdminReply {
        status,
        body: Value::map([
            ("code", Value::String(code.to_owned())),
            ("message", Value::String(message.to_owned())),
            (
                "data",
                Value::map([("status", Value::Int(i64::from(status)))]),
            ),
        ]),
        headers: Vec::new(),
    }
}

impl LiveHandshake for AdminHandshake {
    fn answer(&self, call: &AdminCall) -> AdminReply {
        if let Some(origin) = call.header("origin")
            && !self.origin_allowed(origin)
        {
            return refusal(
                403,
                ORIGIN_CODE,
                "This origin may not open a live connection.",
            );
        }
        let offered = call.header(LIVE_PROTOCOLS_HEADER).unwrap_or_default();
        if !offered
            .split(',')
            .any(|protocol| protocol.trim() == SUBPROTOCOL)
        {
            return refusal(
                400,
                PROTOCOL_CODE,
                "The live connection needs the ss-jsonrpc.v1 protocol.",
            );
        }
        AdminReply {
            status: 200,
            body: Value::map([
                (
                    "protocols",
                    Value::List(vec![Value::String(SUBPROTOCOL.to_owned())]),
                ),
                (
                    "maxBatch",
                    Value::Int(i64::try_from((self.max_batch)()).unwrap_or(i64::MAX)),
                ),
                ("user", Value::Int(call.user.map_or(0, |u| u as i64))),
            ]),
            headers: vec![
                (LIVE_ACCEPT_HEADER.to_owned(), SUBPROTOCOL.to_owned()),
                ("Cache-Control".to_owned(), "no-store".to_owned()),
            ],
        }
    }
}
