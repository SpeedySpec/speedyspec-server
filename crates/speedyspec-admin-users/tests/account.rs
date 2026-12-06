//! `users/{id}/sessions`, `users/{id}/password-reset`, `users/{id}/application-passwords` and
//! `application-passwords/authorize`.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::AdminReply;
use speedyspec_admin_users::{
    APPLICATION_PASSWORDS_AUTHORIZE, AuthorizeAnswer, USERS_APPLICATION_PASSWORDS,
    USERS_PASSWORD_RESET, USERS_SESSIONS_DESTROY,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_users_contracts::{ApplicationPassword, Redacted, UserWriteError};
use support::{APP_PASSWORD, World, area, refusal, s, wp_error};

/// A valid application ID.
const APP_ID: &str = "0b6e4c4a-3f1d-4a8e-9a3b-6f5d2c1e8a90";

/// The sha256 of `''`: the verifier `WP_Session_Tokens::destroy_others( '' )` keeps, which no session has.
const EMPTY_VERIFIER: &str = "e3b0c44298fc1c149afbe4c8996fb92427ae41e4649b934ca495991b7852b855";

fn call(world: World, name: &str, method: RestMethod, target: i64) -> AdminReply {
    Rc::new(world).call(
        name,
        method,
        Some(1),
        &[("id", Value::String(target.to_string()))],
        &[],
    )
}

fn message(reply: &AdminReply) -> Value {
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    reply.body.clone()
}

// ---- users/{id}/sessions ----------------------------------------------------------------------------------------

#[test]
fn sessions_own_keeps_current() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[1]);
    let sessions = world.sessions.clone().unwrap();
    let scope = world.scope.clone();
    let reply = call(world, USERS_SESSIONS_DESTROY, RestMethod::Delete, 1);
    assert_eq!(
        message(&reply),
        Value::map([("message", s("You are now logged out everywhere else."))])
    );
    assert_eq!(
        *sessions.destroyed.borrow(),
        vec![(1, Some("session-verifier".to_owned()))]
    );
    assert_eq!(*scope.runs.borrow(), vec!["user".to_owned()]);
}

#[test]
fn sessions_own_without_session_keeps_nothing() {
    // An application password: wp_get_session_token() is '', so destroy_others( '' ) keeps no session.
    let mut world = World::new();
    world.grant(&["exist"]);
    world.editable(&[1]);
    world.current_session = None;
    let sessions = world.sessions.clone().unwrap();
    let reply = call(world, USERS_SESSIONS_DESTROY, RestMethod::Delete, 1);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        *sessions.destroyed.borrow(),
        vec![(1, Some(EMPTY_VERIFIER.to_owned()))]
    );
}

#[test]
fn sessions_other_destroys_all_message() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    let sessions = world.sessions.clone().unwrap();
    let reply = call(world, USERS_SESSIONS_DESTROY, RestMethod::Delete, 2);
    assert_eq!(
        message(&reply),
        Value::map([("message", s("editor has been logged out."))])
    );
    assert_eq!(*sessions.destroyed.borrow(), vec![(2, None)]);
}

#[test]
fn sessions_refusal_text_destroy_sessions() {
    let text = "Could not log out user sessions. Please try again.";
    let world = World::new();
    world.grant(&["exist"]);
    let sessions = world.sessions.clone().unwrap();
    let reply = call(world, USERS_SESSIONS_DESTROY, RestMethod::Delete, 2);
    assert_eq!(refusal(&reply), (403, "edit_user".into(), text.into()));
    assert!(sessions.destroyed.borrow().is_empty());

    let world = World::new();
    world.grant(&["exist"]);
    let reply = call(world, USERS_SESSIONS_DESTROY, RestMethod::Delete, 99);
    assert_eq!(refusal(&reply), (404, "invalid_user".into(), text.into()));
}

#[test]
fn sessions_unbound_501() {
    let mut world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    world.sessions = None;
    let scope = world.scope.clone();
    let reply = call(world, USERS_SESSIONS_DESTROY, RestMethod::Delete, 2);
    assert_eq!(area(&reply), "sessions");
    assert!(scope.runs.borrow().is_empty());
}

// ---- users/{id}/password-reset ----------------------------------------------------------------------------------

#[test]
fn reset_sends_and_names_user() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    let reset = world.reset.clone().unwrap();
    let scope = world.scope.clone();
    let reply = call(world, USERS_PASSWORD_RESET, RestMethod::Post, 2);
    assert_eq!(
        message(&reply),
        Value::map([("message", s("A password reset link was emailed to editor."))])
    );
    assert_eq!(*reset.asked.borrow(), vec!["editor".to_owned()]);
    assert_eq!(*scope.runs.borrow(), vec!["user".to_owned()]);
}

#[test]
fn reset_refusal_text() {
    let world = World::new();
    world.grant(&["exist"]);
    let reset = world.reset.clone().unwrap();
    let reply = call(world, USERS_PASSWORD_RESET, RestMethod::Post, 2);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "edit_user".into(),
            "Cannot send password reset, permission denied.".into()
        )
    );
    assert!(reset.asked.borrow().is_empty());
}

#[test]
fn reset_mail_failure_error_text() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    *world.reset.as_ref().unwrap().error.borrow_mut() = Some(wp_error(
        "retrieve_password_email_failure",
        "<strong>Error:</strong> The email could not be sent. <a href=\"https://wordpress.org/\">Get support</a>.",
    ));
    let reply = call(world, USERS_PASSWORD_RESET, RestMethod::Post, 2);
    assert_eq!(
        refusal(&reply),
        (
            400,
            "retrieve_password_email_failure".into(),
            "Error: The email could not be sent. Get support.".into()
        )
    );
}

#[test]
fn reset_error_keeps_its_status() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    *world.reset.as_ref().unwrap().error.borrow_mut() = Some(UserWriteError {
        code: "no_password_reset".into(),
        message: "Password reset is not allowed for this user".into(),
        data: speedyspec_php_serialize::PhpValue::Array(vec![(
            speedyspec_php_serialize::PhpKey::Str(b"status".to_vec()),
            speedyspec_php_serialize::PhpValue::Int(403),
        )]),
    });
    let reply = call(world, USERS_PASSWORD_RESET, RestMethod::Post, 2);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "no_password_reset".into(),
            "Password reset is not allowed for this user".into()
        )
    );
}

#[test]
fn reset_unbound_501() {
    let mut world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    world.reset = None;
    assert_eq!(
        area(&call(world, USERS_PASSWORD_RESET, RestMethod::Post, 2)),
        "password-reset"
    );
}

// ---- users/{id}/application-passwords ---------------------------------------------------------------------------

fn item(
    uuid: &str,
    name: &str,
    created: i64,
    used: Option<i64>,
    ip: Option<&str>,
) -> ApplicationPassword {
    ApplicationPassword {
        uuid: uuid.into(),
        app_id: String::new(),
        name: name.into(),
        created,
        last_used: used,
        last_ip: ip.map(String::from),
    }
}

fn row(uuid: &str, name: &str, created: &str, used: &str, ip: &str) -> Value {
    Value::map([
        ("uuid", s(uuid)),
        ("name", s(name)),
        ("created", s(created)),
        ("lastUsed", s(used)),
        ("lastIp", s(ip)),
    ])
}

#[test]
fn app_passwords_rows_reversed_no_hash() {
    let world = World::new();
    world.grant(&["exist", "list_app_passwords"]);
    world.editable(&[2]);
    world
        .app_passwords
        .as_ref()
        .unwrap()
        .list
        .borrow_mut()
        .insert(
            2,
            vec![
                item(
                    "u1",
                    "<b>Phone &amp; tablet</b>",
                    100,
                    Some(200),
                    Some("192.0.2.1"),
                ),
                item("u2", "Laptop", 300, Some(400), Some("192.0.2.2")),
            ],
        );
    let reply = call(world, USERS_APPLICATION_PASSWORDS, RestMethod::Get, 2);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([(
            "items",
            Value::List(vec![
                row("u2", "Laptop", "F j, Y@300", "F j, Y@400", "192.0.2.2"),
                // esc_html() then the list table's text: the name's markup is text, not stripped.
                row(
                    "u1",
                    "<b>Phone & tablet</b>",
                    "F j, Y@100",
                    "F j, Y@200",
                    "192.0.2.1"
                ),
            ])
        )])
    );
}

#[test]
fn app_passwords_never_used_dash() {
    let world = World::new();
    world.grant(&["exist", "list_app_passwords"]);
    world.editable(&[1]);
    world
        .app_passwords
        .as_ref()
        .unwrap()
        .list
        .borrow_mut()
        .insert(1, vec![item("u1", "CLI", 0, None, None)]);
    let reply = call(world, USERS_APPLICATION_PASSWORDS, RestMethod::Get, 1);
    assert_eq!(
        reply.body,
        Value::map([(
            "items",
            Value::List(vec![row("u1", "CLI", "\u{2014}", "\u{2014}", "\u{2014}")])
        )])
    );
}

#[test]
fn app_passwords_list_cap_403() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    let identity = world.identity.clone();
    let reply = call(world, USERS_APPLICATION_PASSWORDS, RestMethod::Get, 2);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "rest_cannot_list_application_passwords".into(),
            "Sorry, you are not allowed to list application passwords for this user.".into()
        )
    );
    assert!(
        identity
            .asked
            .borrow()
            .iter()
            .any(|(_, cap, args)| cap == "list_app_passwords" && args == &vec![Value::Int(2)])
    );
}

#[test]
fn app_passwords_edit_refusal_first() {
    let world = World::new();
    world.grant(&["exist", "list_app_passwords"]);
    let reply = call(world, USERS_APPLICATION_PASSWORDS, RestMethod::Get, 2);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "edit_user".into(),
            "Sorry, you are not allowed to edit this user.".into()
        )
    );
}

#[test]
fn app_passwords_unbound_unavailable() {
    let mut world = World::new();
    world.grant(&["exist", "list_app_passwords"]);
    world.editable(&[2]);
    world.app_passwords = None;
    let reply = call(world, USERS_APPLICATION_PASSWORDS, RestMethod::Get, 2);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            ("items", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![s("application-passwords")])),
        ])
    );
}

// ---- application-passwords/authorize ----------------------------------------------------------------------------

/// A world where application passwords are available and user 1 may create them.
fn authorizing() -> World {
    let world = World::new();
    world.grant(&["exist", "create_app_password"]);
    let app = world.app_passwords.as_ref().unwrap();
    app.available.set(true);
    app.for_user.set(true);
    world
}

fn authorize(world: &Rc<World>, body: &[(&str, Value)]) -> AdminReply {
    world.call(
        APPLICATION_PASSWORDS_AUTHORIZE,
        RestMethod::Post,
        Some(1),
        &[],
        body,
    )
}

fn answer(location: Value, redirect: Value, password: Value, chunked: Value) -> Value {
    Value::map([
        ("location", location),
        ("redirect", redirect),
        ("password", password),
        ("chunked", chunked),
    ])
}

const CHUNKED: &str = "abcd ABCD 1234 efgh EFGH 5678";

#[test]
fn authorize_disabled_501_texts() {
    let world = Rc::new(authorizing());
    world.app_passwords.as_ref().unwrap().for_user.set(false);
    let reply = authorize(&world, &[("approve", Value::Bool(false))]);
    assert_eq!(
        refusal(&reply),
        (
            501,
            "application_passwords_disabled".into(),
            "Application passwords are not available for your account. Please contact the site administrator for assistance.".into()
        )
    );

    world.app_passwords.as_ref().unwrap().available.set(false);
    let reply = authorize(&world, &[("approve", Value::Bool(false))]);
    assert_eq!(
        refusal(&reply),
        (
            501,
            "application_passwords_disabled".into(),
            "Application passwords are not available.".into()
        )
    );
}

#[test]
fn authorize_unbound_501_after_sign_in() {
    let mut world = authorizing();
    world.app_passwords = None;
    let world = Rc::new(world);
    let signed_out = world.call(
        APPLICATION_PASSWORDS_AUTHORIZE,
        RestMethod::Post,
        None,
        &[],
        &[("approve", Value::Bool(true))],
    );
    assert_eq!(refusal(&signed_out).0, 401);
    let reply = authorize(&world, &[("approve", Value::Bool(true))]);
    assert_eq!(area(&reply), "application-passwords");
}

#[test]
fn authorize_approve_required() {
    let world = Rc::new(authorizing());
    let reply = authorize(&world, &[]);
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(
        reply.body.get("code"),
        Some(&s("rest_missing_callback_param"))
    );
    let reply = authorize(&world, &[("approve", s("maybe"))]);
    assert_eq!(reply.body.get("code"), Some(&s("rest_invalid_param")));
    assert!(
        world
            .app_passwords
            .as_ref()
            .unwrap()
            .created
            .borrow()
            .is_empty()
    );
}

#[test]
fn authorize_approve_needs_cap() {
    let world = World::new();
    world.grant(&["exist"]);
    let app = world.app_passwords.clone().unwrap();
    app.available.set(true);
    app.for_user.set(true);
    let world = Rc::new(world);
    let reply = authorize(&world, &[("approve", Value::Bool(true))]);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "rest_cannot_create_application_passwords".into(),
            "Sorry, you are not allowed to create application passwords for this user.".into()
        )
    );
    assert!(app.created.borrow().is_empty());
    // A reject needs no more than being signed in: on the classic screen it is a link.
    let reply = authorize(&world, &[("approve", Value::Bool(false))]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
}

#[test]
fn authorize_invalid_success_url_400_creates_nothing() {
    for (url, code, text) in [
        (
            "javascript:alert(1)",
            "invalid_redirect_url_format",
            "Invalid URL format.",
        ),
        (
            "data:x",
            "invalid_redirect_url_format",
            "Invalid URL format.",
        ),
        (
            "http://remote.example",
            "invalid_redirect_scheme",
            "The URL must be served over a secure connection.",
        ),
        (
            "nohost",
            "invalid_redirect_url_format",
            "Invalid URL format.",
        ),
    ] {
        for (field, approve) in [
            ("success_url", true),
            ("reject_url", true),
            ("reject_url", false),
        ] {
            let world = Rc::new(authorizing());
            let reply = authorize(
                &world,
                &[
                    ("app_name", s("App")),
                    (field, s(url)),
                    ("approve", Value::Bool(approve)),
                ],
            );
            assert_eq!(
                refusal(&reply),
                (400, code.into(), text.into()),
                "{field} {url} {approve}"
            );
            assert!(reply.body.get("location").is_none());
            let app = world.app_passwords.as_ref().unwrap();
            assert!(app.created.borrow().is_empty(), "{field} {url}");
            assert!(app.list.borrow().is_empty());
        }
    }
}

#[test]
fn authorize_invalid_app_id_400() {
    let world = Rc::new(authorizing());
    let reply = authorize(
        &world,
        &[("app_id", s("not-a-uuid")), ("approve", Value::Bool(true))],
    );
    assert_eq!(
        refusal(&reply),
        (
            400,
            "invalid_app_id".into(),
            "The application ID must be a UUID.".into()
        )
    );
}

#[test]
fn authorize_reject_without_url_redirects_dashboard() {
    let world = Rc::new(authorizing());
    let reply = authorize(&world, &[("approve", Value::Bool(false))]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        answer(Value::Null, s(""), Value::Null, Value::Null)
    );
    assert!(
        world
            .app_passwords
            .as_ref()
            .unwrap()
            .created
            .borrow()
            .is_empty()
    );
}

#[test]
fn authorize_reject_with_url_location() {
    let world = Rc::new(authorizing());
    let reply = authorize(
        &world,
        &[
            ("reject_url", s("https://app.example/rejected")),
            ("approve", Value::Bool(false)),
        ],
    );
    assert_eq!(
        reply.body,
        answer(
            s("https://app.example/rejected"),
            Value::Null,
            Value::Null,
            Value::Null
        )
    );
}

#[test]
fn authorize_approve_success_url_query() {
    let world = Rc::new(authorizing());
    let scope = world.scope.clone();
    let reply = authorize(
        &world,
        &[
            ("app_name", s("My App")),
            ("app_id", s(APP_ID)),
            ("success_url", s("https://app.example/cb")),
            ("approve", Value::Bool(true)),
        ],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        answer(
            s(&format!(
                "https://app.example/cb?site_url=https%3A%2F%2Fsite.test&user_login=admin&password={APP_PASSWORD}"
            )),
            Value::Null,
            s(APP_PASSWORD),
            s(CHUNKED)
        )
    );
    let app = world.app_passwords.as_ref().unwrap();
    assert_eq!(
        *app.created.borrow(),
        vec![(1, "My App".to_owned(), APP_ID.to_owned())]
    );
    assert_eq!(*scope.runs.borrow(), vec!["user".to_owned()]);
}

#[test]
fn authorize_approve_no_url_chunked_only() {
    let world = Rc::new(authorizing());
    let reply = authorize(
        &world,
        &[("app_name", s("My App")), ("approve", Value::Bool(true))],
    );
    assert_eq!(
        reply.body,
        answer(Value::Null, Value::Null, s(APP_PASSWORD), s(CHUNKED))
    );
}

#[test]
fn authorize_success_url_in_admin_is_a_redirect() {
    let world = Rc::new(authorizing());
    let reply = authorize(
        &world,
        &[
            ("app_name", s("My App")),
            ("success_url", s("https://site.test/wp-admin/tools.php")),
            ("approve", Value::Bool(true)),
        ],
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body.get("location"), Some(&Value::Null));
    let Some(Value::String(redirect)) = reply.body.get("redirect") else {
        panic!("{:?}", reply.body)
    };
    assert!(redirect.starts_with("tools.php?site_url="), "{redirect}");
}

#[test]
fn authorize_create_error_text() {
    let world = Rc::new(authorizing());
    *world
        .app_passwords
        .as_ref()
        .unwrap()
        .create_error
        .borrow_mut() = Some(wp_error(
        "application_password_empty_name",
        "An application name is required to create an application password.",
    ));
    let reply = authorize(&world, &[("approve", Value::Bool(true))]);
    assert_eq!(
        refusal(&reply),
        (
            400,
            "application_password_empty_name".into(),
            "An application name is required to create an application password.".into()
        )
    );
}

#[test]
fn authorize_password_not_in_debug() {
    // The answer's Debug hides the password everywhere it appears.
    let answer = AuthorizeAnswer {
        location: Some(format!("https://app.example/cb?password={APP_PASSWORD}")),
        redirect: Some(format!("tools.php?password={APP_PASSWORD}")),
        password: Some(Redacted::new(APP_PASSWORD)),
        chunked: Some(Redacted::new(CHUNKED)),
    };
    let debug = format!("{answer:?}");
    assert!(!debug.contains(APP_PASSWORD), "{debug}");
    assert!(!debug.contains(CHUNKED), "{debug}");
    assert_eq!(answer.to_value().get("password"), Some(&s(APP_PASSWORD)));
    assert_eq!(answer.to_value().get("chunked"), Some(&s(CHUNKED)));
    // The chunks alone are redacted too, with no password beside them.
    let chunks_only = AuthorizeAnswer {
        location: None,
        redirect: None,
        password: None,
        chunked: Some(Redacted::new(CHUNKED)),
    };
    let debug = format!("{chunks_only:?}");
    assert!(!debug.contains(CHUNKED), "{debug}");
    assert!(!debug.contains("abcd"), "{debug}");
    // A reject's answer has nothing to hide.
    let reject = AuthorizeAnswer {
        location: Some("https://app.example/rejected".into()),
        redirect: None,
        password: None,
        chunked: None,
    };
    assert!(format!("{reject:?}").contains("https://app.example/rejected"));

    // No error, and no later read, carries it.
    let world = Rc::new(authorizing());
    let approved = authorize(
        &world,
        &[("app_name", s("My App")), ("approve", Value::Bool(true))],
    );
    assert_eq!(approved.status, 200);
    for body in [
        vec![
            ("success_url", s("javascript:alert(1)")),
            ("approve", Value::Bool(true)),
        ],
        vec![("app_id", s("x")), ("approve", Value::Bool(true))],
    ] {
        let reply = authorize(&world, &body);
        assert!(!format!("{reply:?}").contains(APP_PASSWORD));
    }
    *world
        .app_passwords
        .as_ref()
        .unwrap()
        .create_error
        .borrow_mut() = Some(wp_error("db_error", "Could not save application password."));
    let reply = authorize(&world, &[("approve", Value::Bool(true))]);
    assert!(!format!("{reply:?}").contains(APP_PASSWORD));
    world.grant(&["list_app_passwords"]);
    world.editable(&[1]);
    let read = world.call(
        USERS_APPLICATION_PASSWORDS,
        RestMethod::Get,
        Some(1),
        &[("id", s("1"))],
        &[],
    );
    assert_eq!(read.status, 200, "{:?}", read.body);
    let Some(Value::List(items)) = read.body.get("items") else {
        panic!("{:?}", read.body)
    };
    assert_eq!(items.len(), 1);
    assert!(!format!("{read:?}").contains(APP_PASSWORD));
    assert!(!format!("{read:?}").contains("abcd"));
}
