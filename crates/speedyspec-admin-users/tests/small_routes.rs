//! `users/generate-password`, `users/me/color-scheme` and `users/me/email-change`, and the routes registered before
//! their tasks land.

mod support;

use std::rc::Rc;

use speedyspec_admin_contracts::RouteHandler;
use speedyspec_admin_users::{
    APPLICATION_PASSWORDS_AUTHORIZE, USERS_ADD_EXISTING, USERS_APPLICATION_PASSWORDS, USERS_BULK,
    USERS_COLOR_SCHEME, USERS_CREATE, USERS_DELETE, USERS_EMAIL_CHANGE_DISMISS,
    USERS_GENERATE_PASSWORD, USERS_PASSWORD_RESET, USERS_REMOVE, USERS_SESSIONS_DESTROY,
    USERS_SUGGEST, USERS_UPDATE,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use support::{World, area, refusal, s};

fn generate(world: World, user: Option<u64>) -> speedyspec_admin_contracts::AdminReply {
    Rc::new(world).call(USERS_GENERATE_PASSWORD, RestMethod::Get, user, &[], &[])
}

// ---- users/generate-password ------------------------------------------------------------------------------------

#[test]
fn generate_password_24() {
    let world = World::new();
    world.grant(&["exist"]);
    let passwords = world.passwords.clone().unwrap();
    let reply = generate(world, Some(1));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([("password", s("Gen3rated!Pass(word)24ch"))])
    );
    // wp_generate_password( 24 ): special characters on, extra special off (the port's own default).
    assert_eq!(*passwords.calls.borrow(), vec![(24, true)]);
}

#[test]
fn generate_password_unbound_501() {
    let mut world = World::new();
    world.grant(&["exist"]);
    world.passwords = None;
    assert_eq!(area(&generate(world, Some(1))), "passwords");
}

#[test]
fn generate_password_signed_out_401() {
    let world = World::new();
    world.grant(&["exist"]);
    let passwords = world.passwords.clone().unwrap();
    let reply = generate(world, None);
    assert_eq!(
        refusal(&reply),
        (
            401,
            "rest_not_logged_in".into(),
            "You are not currently logged in.".into()
        )
    );
    assert!(passwords.calls.borrow().is_empty());
}

#[test]
fn generate_password_port_failure_500_write_failed() {
    let world = World::new();
    world.grant(&["exist"]);
    *world.passwords.as_ref().unwrap().password.borrow_mut() = Err("no entropy".into());
    let reply = generate(world, Some(1));
    assert_eq!(
        refusal(&reply),
        (
            500,
            "user_write_failed".into(),
            "An error has occurred. Please reload the page and try again.".into()
        )
    );
}

#[test]
fn unbound_check_after_permission() {
    let mut world = World::new();
    world.grant(&["exist"]);
    world.passwords = None;
    let world = Rc::new(world);
    let reply = world.call(USERS_GENERATE_PASSWORD, RestMethod::Get, None, &[], &[]);
    assert_eq!(refusal(&reply).0, 401, "signed out is 401, not 501");
    // Without `exist` (a user with no role on this site): 403 before 501.
    world.identity.granted.borrow_mut().clear();
    let reply = world.call(USERS_GENERATE_PASSWORD, RestMethod::Get, Some(1), &[], &[]);
    assert_eq!(refusal(&reply).0, 403);
}

// ---- users/me/color-scheme --------------------------------------------------------------------------------------

fn scheme(
    world: &Rc<World>,
    user: Option<u64>,
    body: &[(&str, Value)],
) -> speedyspec_admin_contracts::AdminReply {
    world.call(USERS_COLOR_SCHEME, RestMethod::Post, user, &[], body)
}

#[test]
fn color_scheme_unknown_400() {
    let world = World::new();
    world.grant(&["exist"]);
    let world = Rc::new(world);
    let reply = scheme(&world, Some(1), &[("scheme", s("Ocean!"))]);
    assert_eq!(
        refusal(&reply),
        (
            400,
            "invalid_color_scheme".into(),
            "That color scheme is not available.".into()
        )
    );
    // sanitize_key() saw the scheme as given; nothing was stored; the check ran inside the write.
    assert_eq!(*world.helpers.sanitized.borrow(), vec!["Ocean!".to_owned()]);
    assert!(world.meta.updates.borrow().is_empty());
    assert_eq!(*world.scope.runs.borrow(), vec!["user".to_owned()]);
}

#[test]
fn color_scheme_saves_and_answers_classes() {
    let world = World::new();
    world.grant(&["exist"]);
    let world = Rc::new(world);
    // No previous scheme: `admin-color-` and the empty string.
    let reply = scheme(&world, Some(2), &[("scheme", s("Midnight"))]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            ("previousScheme", s("admin-color-")),
            ("currentScheme", s("admin-color-midnight")),
        ])
    );
    assert_eq!(
        world.meta.value(2, "admin_color"),
        Some(PhpValue::Str(b"midnight".to_vec()))
    );
    // Again: the previous one is now `midnight`.
    let reply = scheme(&world, Some(2), &[("scheme", s("light"))]);
    assert_eq!(
        reply.body,
        Value::map([
            ("previousScheme", s("admin-color-midnight")),
            ("currentScheme", s("admin-color-light")),
        ])
    );
    assert_eq!(world.scope.runs.borrow().len(), 2);
}

#[test]
fn color_scheme_includes_a_plugins_scheme() {
    let world = World::new();
    world.grant(&["exist"]);
    world.color_schemes.0.borrow_mut().push("acme".into());
    let reply = scheme(&Rc::new(world), Some(1), &[("scheme", s("acme"))]);
    assert_eq!(reply.status, 200, "{:?}", reply.body);
}

#[test]
fn color_scheme_missing_param_400() {
    let world = World::new();
    world.grant(&["exist"]);
    let world = Rc::new(world);
    // Checked before the permission, as WordPress's REST server does: signed out still gets the 400.
    for user in [Some(1), None] {
        let reply = scheme(&world, user, &[]);
        assert_eq!(
            refusal(&reply),
            (
                400,
                "rest_missing_callback_param".into(),
                "Missing parameter(s): scheme".into()
            )
        );
        assert_eq!(
            reply.body.get("data").and_then(|d| d.get("params")),
            Some(&Value::List(vec![s("scheme")]))
        );
    }
    let reply = scheme(&world, Some(1), &[("scheme", Value::Null)]);
    assert_eq!(refusal(&reply).1, "rest_missing_callback_param");
    let reply = scheme(&world, Some(1), &[("scheme", Value::Int(4))]);
    assert_eq!(
        refusal(&reply),
        (
            400,
            "rest_invalid_param".into(),
            "Invalid parameter(s): scheme".into()
        )
    );
    assert!(world.scope.runs.borrow().is_empty());
}

#[test]
fn color_scheme_signed_out_401() {
    let world = Rc::new(World::new());
    let reply = scheme(&world, None, &[("scheme", s("light"))]);
    assert_eq!(refusal(&reply).0, 401);
    assert!(world.scope.runs.borrow().is_empty());
}

#[test]
fn color_scheme_meta_failure_500_write_failed() {
    let world = World::new();
    world.grant(&["exist"]);
    world.meta.fail.set(true);
    let reply = scheme(&Rc::new(world), Some(1), &[("scheme", s("light"))]);
    assert_eq!(
        refusal(&reply),
        (
            500,
            "user_write_failed".into(),
            "An error has occurred. Please reload the page and try again.".into()
        )
    );
}

#[test]
fn color_scheme_filter_die_is_user_write_died() {
    use speedyspec_admin_shell::ShellFailure;
    let world = World::new();
    world.grant(&["exist"]);
    *world.helpers.sanitize_key_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "Stopped by a <b>plugin</b>.".into(),
        status: 418,
    });
    let world = Rc::new(world);
    let reply = scheme(&world, Some(1), &[("scheme", s("light"))]);
    // The scope's answer, its message made text; never the helpers' copy of the same failure (`wp_die`).
    assert_eq!(
        refusal(&reply),
        (418, "user_write_died".into(), "Stopped by a plugin.".into())
    );
    assert!(world.meta.updates.borrow().is_empty());
    assert!(
        world.helpers.failure.borrow().is_none(),
        "the failure was consumed"
    );

    *world.helpers.sanitize_key_fails.borrow_mut() = Some(ShellFailure::Thrown {
        detail: "TypeError".into(),
    });
    let reply = scheme(&world, Some(1), &[("scheme", s("light"))]);
    assert_eq!(refusal(&reply).0, 500);
    assert_eq!(refusal(&reply).1, "user_write_failed");
}

// ---- users/me/email-change --------------------------------------------------------------------------------------

fn dismiss(world: &Rc<World>, user: Option<u64>) -> speedyspec_admin_contracts::AdminReply {
    world.call(
        USERS_EMAIL_CHANGE_DISMISS,
        RestMethod::Delete,
        user,
        &[],
        &[],
    )
}

#[test]
fn email_change_dismiss_deletes_meta_and_redirects() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    world
        .meta
        .set(2, "_new_email", "a:2:{s:4:\"hash\";s:1:\"x\";}");
    let world = Rc::new(world);
    let reply = dismiss(&world, Some(2));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", s("profile.php?updated=true")),
            ("location", Value::Null)
        ])
    );
    assert_eq!(world.meta.value(2, "_new_email"), None);
    assert_eq!(
        *world.meta.deletes.borrow(),
        vec![(2, "_new_email".to_owned())]
    );
    assert_eq!(*world.scope.runs.borrow(), vec!["user".to_owned()]);
}

#[test]
fn email_change_signed_out_401() {
    let world = Rc::new(World::new());
    let reply = dismiss(&world, None);
    assert_eq!(
        refusal(&reply),
        (
            401,
            "rest_not_logged_in".into(),
            "You are not currently logged in.".into()
        )
    );
    assert!(world.meta.deletes.borrow().is_empty());
}

#[test]
fn email_change_refused_without_edit_user() {
    let world = World::new();
    world.grant(&["exist"]);
    let world = Rc::new(world);
    let reply = dismiss(&world, Some(2));
    assert_eq!(
        refusal(&reply),
        (
            403,
            "edit_user".into(),
            "Sorry, you are not allowed to edit this user.".into()
        )
    );
    assert!(world.meta.deletes.borrow().is_empty());
    assert!(world.scope.runs.borrow().is_empty());
}

#[test]
fn email_change_meta_failure_500_write_failed() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[2]);
    world.meta.fail.set(true);
    let reply = dismiss(&Rc::new(world), Some(2));
    assert_eq!(refusal(&reply).1, "user_write_failed");
}

// ---- The registrar ----------------------------------------------------------------------------------------------

#[test]
fn every_users_route_registered() {
    let world = Rc::new(World::new());
    let routes = world.routes();
    let table: Vec<(String, String, Vec<RestMethod>, bool)> = routes
        .iter()
        .map(|r| {
            (
                r.name.as_str().to_owned(),
                r.route.clone(),
                r.methods.clone(),
                matches!(r.handler, RouteHandler::Operation(_)),
            )
        })
        .collect();
    let id = "(?P<id>[\\d]+)";
    let want: Vec<(&str, String, RestMethod, bool)> = vec![
        (USERS_CREATE, "/users".into(), RestMethod::Post, true),
        (USERS_BULK, "/users/bulk".into(), RestMethod::Post, true),
        (
            USERS_DELETE,
            "/users/delete".into(),
            RestMethod::Post,
            false,
        ),
        (
            USERS_REMOVE,
            "/users/remove".into(),
            RestMethod::Post,
            false,
        ),
        (
            USERS_ADD_EXISTING,
            "/users/existing".into(),
            RestMethod::Post,
            true,
        ),
        (
            USERS_SUGGEST,
            "/users/suggest".into(),
            RestMethod::Get,
            true,
        ),
        (
            USERS_GENERATE_PASSWORD,
            "/users/generate-password".into(),
            RestMethod::Get,
            false,
        ),
        (USERS_UPDATE, format!("/users/{id}"), RestMethod::Post, true),
        (
            USERS_SESSIONS_DESTROY,
            format!("/users/{id}/sessions"),
            RestMethod::Delete,
            true,
        ),
        (
            USERS_PASSWORD_RESET,
            format!("/users/{id}/password-reset"),
            RestMethod::Post,
            true,
        ),
        (
            USERS_APPLICATION_PASSWORDS,
            format!("/users/{id}/application-passwords"),
            RestMethod::Get,
            true,
        ),
        (
            USERS_EMAIL_CHANGE_DISMISS,
            "/users/me/email-change".into(),
            RestMethod::Delete,
            true,
        ),
        (
            USERS_COLOR_SCHEME,
            "/users/me/color-scheme".into(),
            RestMethod::Post,
            false,
        ),
        (
            APPLICATION_PASSWORDS_AUTHORIZE,
            "/application-passwords/authorize".into(),
            RestMethod::Post,
            false,
        ),
    ];
    let want: Vec<(String, String, Vec<RestMethod>, bool)> = want
        .into_iter()
        .map(|(n, r, m, o)| (n.to_owned(), r, vec![m], o))
        .collect();
    assert_eq!(table, want);
    // Every operation route fires a hook; every plain one none.
    for route in &routes {
        let operation = matches!(route.handler, RouteHandler::Operation(_));
        assert_eq!(
            !route.hooks.is_empty(),
            operation,
            "{}",
            route.name.as_str()
        );
    }
}

#[test]
fn routes_before_their_task_answer_501_users() {
    let world = Rc::new(World::new());
    world.grant(&["exist", "list_users", "create_users"]);
    for (name, method) in [
        (USERS_CREATE, RestMethod::Post),
        (USERS_BULK, RestMethod::Post),
        (USERS_DELETE, RestMethod::Post),
        (USERS_REMOVE, RestMethod::Post),
        (USERS_ADD_EXISTING, RestMethod::Post),
        (USERS_SUGGEST, RestMethod::Get),
        (USERS_UPDATE, RestMethod::Post),
        (USERS_SESSIONS_DESTROY, RestMethod::Delete),
        (USERS_PASSWORD_RESET, RestMethod::Post),
        (USERS_APPLICATION_PASSWORDS, RestMethod::Get),
        (APPLICATION_PASSWORDS_AUTHORIZE, RestMethod::Post),
    ] {
        let reply = world.call(name, method, Some(1), &[("id", Value::Int(1))], &[]);
        assert_eq!(area(&reply), "users", "{name}");
    }
}
