//! The live handshake and the per-call session re-check, over fake users ports bound in a test container.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminOrigins, RouteName};
use speedyspec_admin_php::{AdminHandshake, SessionLiveGuard};
use speedyspec_container::Container;
use speedyspec_live_contracts::{LiveCredential, LiveGuard};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_transport_live::LiveHandshake;
use speedyspec_wp_users_contracts::{
    AUTHENTICATION, AuthFailure, Authentication, Credentials, SESSION_TOKENS, SessionClaims,
    SessionMethod, SessionTokens, SignedIn, TokenIssueError, TokenRejected, UserError, UserId,
};

const COOKIE_NAME: &str = "wordpress_logged_in_x";

/// Live sessions as `(user, verifier)`, and the cookie values that validate, as `value -> user`.
#[derive(Default)]
struct World {
    sessions: Vec<(i64, String)>,
    cookies: Vec<(String, i64)>,
}

struct FakeAuth(Rc<RefCell<World>>);

impl Authentication for FakeAuth {
    fn sign_on(&self, _: &Credentials) -> Result<SignedIn, AuthFailure> {
        unimplemented!()
    }
    fn application_password_session(&self, _: UserId, _: &str) -> Result<SignedIn, AuthFailure> {
        panic!("a re-check must not sign in")
    }
    fn session_active(&self, user: UserId, verifier: &str) -> Result<bool, UserError> {
        Ok(self
            .0
            .borrow()
            .sessions
            .iter()
            .any(|(u, v)| *u == user.0 && v == verifier))
    }
    fn end_session(&self, _: UserId, _: &str) -> Result<(), UserError> {
        unimplemented!()
    }
    fn log_out(&self, _: UserId) -> Result<Vec<String>, UserError> {
        unimplemented!()
    }
    fn validate_logged_in(&self, value: &str) -> Option<UserId> {
        self.0
            .borrow()
            .cookies
            .iter()
            .find(|(v, _)| v == value)
            .map(|(_, u)| UserId(*u))
    }
    fn logged_in_cookie_name(&self) -> String {
        COOKIE_NAME.to_owned()
    }
}

/// Tokens as `token -> (user, verifier)`; verifying checks nothing else.
struct FakeTokens(Vec<(&'static str, i64, &'static str)>);

impl SessionTokens for FakeTokens {
    fn issue(&self, _: &SignedIn, _: SessionMethod) -> Result<String, TokenIssueError> {
        unimplemented!()
    }
    fn verify(&self, token: &str) -> Result<SessionClaims, TokenRejected> {
        let (_, user, session) = self
            .0
            .iter()
            .find(|(t, ..)| *t == token)
            .ok_or(TokenRejected::Signature)?;
        Ok(SessionClaims {
            user: UserId(*user),
            session: (*session).to_owned(),
            method: SessionMethod::Password,
            issued: 0,
            expires: i64::MAX,
            id: "jti".to_owned(),
        })
    }
}

fn bound(world: &Rc<RefCell<World>>) -> Rc<Container> {
    let container = Rc::new(Container::new());
    let auth = world.clone();
    container.bind_port::<dyn Authentication>(AUTHENTICATION, move |_, _| {
        Ok(Rc::new(FakeAuth(auth.clone())) as Rc<dyn Authentication>)
    });
    container.bind_port::<dyn SessionTokens>(SESSION_TOKENS, |_, _| {
        Ok(Rc::new(FakeTokens(vec![
            ("tok-7", 7, "sid-7"),
            ("tok-8", 8, "sid-8"),
        ])) as Rc<dyn SessionTokens>)
    });
    container
}

fn world() -> Rc<RefCell<World>> {
    Rc::new(RefCell::new(World {
        sessions: vec![(7, "sid-7".into()), (8, "sid-8".into())],
        cookies: vec![
            ("John Smith|abc".into(), 9),
            ("seven|abc".into(), 7),
            ("eight|abc".into(), 8),
        ],
    }))
}

fn refused() -> Result<(), (u16, String)> {
    Err((401, "ss_admin_invalid_session".to_owned()))
}

#[test]
fn bearer_recheck_follows_the_session() {
    let w = world();
    let guard = SessionLiveGuard::new(bound(&w));
    let bearer = LiveCredential::Bearer("tok-7".into());
    assert_eq!(guard.recheck(&bearer, Some(7)), Ok(()));
    // Another user's frame.
    assert_eq!(guard.recheck(&bearer, Some(8)), refused());
    // Unknown token.
    assert_eq!(
        guard.recheck(&LiveCredential::Bearer("nope".into()), Some(7)),
        refused()
    );
    // Revoked between calls.
    w.borrow_mut().sessions.retain(|(u, _)| *u != 7);
    assert_eq!(guard.recheck(&bearer, Some(7)), refused());
}

#[test]
fn cookie_recheck_names_the_user_by_the_logged_in_cookie() {
    let w = world();
    let guard = SessionLiveGuard::new(bound(&w));
    let header = format!("a=b; {COOKIE_NAME}=seven%7Cabc; c=d");
    let cookie = LiveCredential::Cookie(header);
    assert_eq!(guard.recheck(&cookie, Some(7)), Ok(()));
    // The cookie is for another user.
    assert_eq!(guard.recheck(&cookie, Some(8)), refused());
    // Logged out between calls: the cookie no longer validates.
    w.borrow_mut().cookies.clear();
    assert_eq!(guard.recheck(&cookie, Some(7)), refused());
    // No logged_in cookie in the header.
    let other = LiveCredential::Cookie("a=b".into());
    assert_eq!(guard.recheck(&other, Some(7)), refused());
}

#[test]
fn basic_rides_on_the_frames_own_authentication() {
    let guard = SessionLiveGuard::new(bound(&world()));
    let basic = LiveCredential::Basic("dTpw".into());
    assert_eq!(guard.recheck(&basic, Some(7)), Ok(()));
}

#[test]
fn signed_out_frames_stay_ok_and_a_missing_credential_names_no_user() {
    let guard = SessionLiveGuard::new(bound(&world()));
    assert_eq!(guard.recheck(&LiveCredential::None, None), Ok(()));
    assert_eq!(
        guard.recheck(&LiveCredential::Cookie("a=b".into()), None),
        Ok(())
    );
    assert_eq!(guard.recheck(&LiveCredential::None, Some(7)), refused());
}

#[test]
fn unbound_ports_fail_closed() {
    let guard = SessionLiveGuard::new(Rc::new(Container::new()));
    assert_eq!(
        guard.recheck(&LiveCredential::Bearer("tok-7".into()), Some(7)),
        refused()
    );
    assert_eq!(
        guard.recheck(
            &LiveCredential::Cookie(format!("{COOKIE_NAME}=seven%7Cabc")),
            Some(7)
        ),
        refused()
    );
    // Nothing to check for a signed-out frame.
    assert_eq!(guard.recheck(&LiveCredential::None, None), Ok(()));
}

fn handshake() -> AdminHandshake {
    let origins = AdminOrigins::parse_list("https://admin.example").unwrap();
    AdminHandshake::new(
        Rc::new(origins),
        Rc::new(|| "https://site.example".to_owned()),
    )
    .with_max_batch(Rc::new(|| 25))
}

fn call(headers: &[(&str, &str)], user: Option<u64>) -> AdminCall {
    let mut map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, value) in headers {
        map.entry(name.to_ascii_lowercase().replace('-', "_"))
            .or_default()
            .push((*value).to_owned());
    }
    AdminCall {
        route: RouteName::new("ss-admin-api/live").unwrap(),
        method: RestMethod::Get,
        path_params: BTreeMap::new(),
        query: BTreeMap::new(),
        body: Value::Null,
        user,
        headers: map,
        raw_body: Vec::new(),
    }
}

const PROTOCOLS: (&str, &str) = ("X-SS-Live-Protocols", "other.v9, ss-jsonrpc.v1");

#[test]
fn a_foreign_origin_is_refused() {
    let reply = handshake().answer(&call(
        &[("Origin", "https://evil.example"), PROTOCOLS],
        Some(7),
    ));
    assert_eq!(reply.status, 403);
    assert_eq!(
        reply.body.get("code"),
        Some(&Value::String("ss_admin_live_origin".into()))
    );
}

#[test]
fn the_sites_own_and_an_allow_listed_origin_are_accepted() {
    for origin in ["https://site.example", "https://admin.example"] {
        let reply = handshake().answer(&call(&[("Origin", origin), PROTOCOLS], Some(7)));
        assert_eq!(reply.status, 200, "{origin}");
        assert!(
            reply
                .headers
                .contains(&("X-SS-Live-Accept".to_owned(), "ss-jsonrpc.v1".to_owned()))
        );
        assert!(
            reply
                .headers
                .contains(&("Cache-Control".to_owned(), "no-store".to_owned()))
        );
        assert_eq!(
            reply.body,
            Value::map([
                (
                    "protocols",
                    Value::List(vec![Value::String("ss-jsonrpc.v1".into())])
                ),
                ("maxBatch", Value::Int(25)),
                ("user", Value::Int(7)),
            ])
        );
    }
}

#[test]
fn no_origin_and_no_user_is_a_signed_out_handshake() {
    let reply = handshake().answer(&call(&[PROTOCOLS], None));
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.get("user"), Some(&Value::Int(0)));
}

#[test]
fn the_protocol_is_required() {
    for headers in [
        vec![("Origin", "https://site.example")],
        vec![("X-SS-Live-Protocols", "other.v9")],
    ] {
        let reply = handshake().answer(&call(&headers, Some(7)));
        assert_eq!(reply.status, 400);
        assert_eq!(
            reply.body.get("code"),
            Some(&Value::String("ss_admin_live_protocol".into()))
        );
    }
}

#[test]
fn nothing_php_visible_is_added() {
    let names: Vec<String> = speedyspec_admin_php::AdminArea::stubs()
        .into_iter()
        .map(|s| s.name)
        .collect();
    assert!(
        names
            .iter()
            .all(|n| !n.to_ascii_lowercase().contains("live")),
        "{names:?}"
    );
    let stubs = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/stubs/speedyspec-admin.php"
    ))
    .unwrap();
    assert!(!stubs.to_ascii_lowercase().contains("live"));
}

#[test]
fn a_cookie_for_a_login_with_a_space_is_decoded_as_php_does() {
    let guard = SessionLiveGuard::new(bound(&world()));
    // `setcookie()` writes the space as `+`, the `|` as `%7C`.
    let cookie = LiveCredential::Cookie(format!("{COOKIE_NAME}=John+Smith%7Cabc"));
    assert_eq!(guard.recheck(&cookie, Some(9)), Ok(()));
}
