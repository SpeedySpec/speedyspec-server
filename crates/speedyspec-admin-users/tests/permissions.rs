//! The reference controller's permission checks: `check_capability()`, `check_user_edit()` and
//! `_wp_admin_user_edit_refusal()`, in their order.

mod support;

use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_users::permissions::{check_capability, check_user_edit, user_edit_refusal};
use support::World;

fn handler(code: &str, message: &str, status: u16) -> AdminError {
    AdminError::Handler {
        code: code.into(),
        message: message.into(),
        status,
    }
}

#[test]
fn signed_out_401() {
    let world = World::new();
    world.grant(&["list_users"]);
    let p = world.ports();
    let refused = check_capability(
        &p,
        None,
        "list_users",
        "Sorry, you are not allowed to list users.",
    );
    assert_eq!(
        refused,
        Err(handler(
            "rest_not_logged_in",
            "You are not currently logged in.",
            401
        ))
    );
    // check_user_edit() is signed in first too, before the user is looked up.
    assert_eq!(
        check_user_edit(&world.ports(), None, 99, None),
        Err(handler(
            "rest_not_logged_in",
            "You are not currently logged in.",
            401
        ))
    );
}

#[test]
fn missing_cap_403_message() {
    let world = World::new();
    world.grant(&["exist"]);
    let p = world.ports();
    assert_eq!(
        check_capability(
            &p,
            Some(1),
            "list_users",
            "Sorry, you are not allowed to list users."
        ),
        Err(handler(
            "user_forbidden",
            "Sorry, you are not allowed to list users.",
            403
        ))
    );
    // `exist` with the reference's empty message.
    world.identity.granted.borrow_mut().clear();
    assert_eq!(
        check_capability(&p, Some(1), "exist", ""),
        Err(handler("user_forbidden", "", 403))
    );
    world.grant(&["list_users"]);
    assert_eq!(check_capability(&p, Some(1), "list_users", "No."), Ok(()));
}

#[test]
fn edit_refusal_unknown_user_404() {
    let world = World::new();
    world.grant(&["exist"]);
    world.editable(&[1, 2, 99]);
    let p = world.ports();
    let invalid = handler("invalid_user", "Invalid user ID.", 404);
    assert_eq!(user_edit_refusal(&p, Some(1), 99), Some(invalid.clone()));
    assert_eq!(user_edit_refusal(&p, Some(1), 0), Some(invalid.clone()));
    assert_eq!(check_user_edit(&p, Some(1), 99, None), Err(invalid));
    // Nobody asked whether the caller may edit a user who does not exist.
    assert!(
        !world
            .identity
            .asked
            .borrow()
            .iter()
            .any(|(_, cap, _)| cap == "edit_user")
    );
}

#[test]
fn edit_refusal_multisite_filter_false_403() {
    let mut world = World::new();
    world.multisite = true;
    world.grant(&["exist"]);
    world.editable(&[2]);
    world.hooks.edit_any.set(false);
    let p = world.ports();
    assert_eq!(
        user_edit_refusal(&p, Some(1), 2),
        Some(handler(
            "edit_user",
            "Sorry, you are not allowed to edit this user.",
            403
        ))
    );
    assert_eq!(world.hooks.count("enable_edit_any_user_configuration"), 1);
    // `edit_user` is never asked once the filter refused.
    assert!(
        !world
            .identity
            .asked
            .borrow()
            .iter()
            .any(|(_, cap, _)| cap == "edit_user")
    );

    // A network administrator is never asked about.
    world.grant(&["manage_network_users"]);
    assert_eq!(user_edit_refusal(&p, Some(1), 2), None);
    assert_eq!(world.hooks.count("enable_edit_any_user_configuration"), 1);
}

#[test]
fn edit_refusal_single_site_never_calls_filter() {
    let world = World::new();
    world.grant(&["exist"]);
    world.hooks.edit_any.set(false);
    let p = world.ports();
    // Without `edit_user` on user 2: refused by the capability, not the filter.
    assert_eq!(
        user_edit_refusal(&p, Some(1), 2),
        Some(handler(
            "edit_user",
            "Sorry, you are not allowed to edit this user.",
            403
        ))
    );
    world.editable(&[2]);
    assert_eq!(user_edit_refusal(&p, Some(1), 2), None);
    assert_eq!(world.hooks.count("enable_edit_any_user_configuration"), 0);
}

#[test]
fn edit_refusal_own_user_skips_filter() {
    let mut world = World::new();
    world.multisite = true;
    world.grant(&["exist"]);
    world.editable(&[1]);
    world.hooks.edit_any.set(false);
    let p = world.ports();
    assert_eq!(user_edit_refusal(&p, Some(1), 1), None);
    assert_eq!(world.hooks.count("enable_edit_any_user_configuration"), 0);
    // `edit_user` is still asked for oneself.
    assert!(
        world
            .identity
            .asked
            .borrow()
            .iter()
            .any(|(user, cap, args)| {
                *user == Some(1)
                    && cap == "edit_user"
                    && args == &[speedyspec_operation_contracts::Value::Int(1)]
            })
    );
}

#[test]
fn custom_message_keeps_code_and_status() {
    let world = World::new();
    world.grant(&["exist"]);
    let p = world.ports();
    let message = "Could not log out user sessions. Please try again.";
    assert_eq!(
        check_user_edit(&p, Some(1), 2, Some(message)),
        Err(handler("edit_user", message, 403))
    );
    assert_eq!(
        check_user_edit(&p, Some(1), 99, Some(message)),
        Err(handler("invalid_user", message, 404))
    );
    world.editable(&[2]);
    assert_eq!(check_user_edit(&p, Some(1), 2, Some(message)), Ok(()));
}

#[test]
fn edit_refusal_unbound_users_501_after_sign_in() {
    let mut world = World::new();
    world.users = None;
    world.grant(&["exist"]);
    let p = world.ports();
    assert_eq!(
        check_user_edit(&p, Some(1), 2, None),
        Err(AdminError::Unavailable {
            area: "users".into()
        })
    );
    // Signed out is still 401.
    assert_eq!(
        check_user_edit(&p, None, 2, None)
            .map_err(|e| matches!(e, AdminError::Handler { status: 401, .. })),
        Err(true)
    );
}
