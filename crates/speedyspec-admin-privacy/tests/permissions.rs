//! The permission checks of the request routes (`permissions_check()`): signed in, then the capability of the
//! screen of the request type, before any id is read; for a Retry without a type, the type of the request it names.

mod support;

use std::rc::Rc;

use speedyspec_operation_contracts::Value;
use support::*;

/// Export needs `export_others_personal_data`, with the export screen's text; nothing is read or written without it.
#[test]
fn export_needs_export_cap() {
    let world = Rc::new(World::new());
    world.posts.add(5, "user_request", EXPORT);
    let refused = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(EXPORT)),
            ("action", s("resend")),
            ("ids", Value::List(vec![Value::Int(5)])),
        ],
    );
    assert_eq!(
        refusal(&refused),
        (
            403,
            "privacy_requests_forbidden".into(),
            "Sorry, you are not allowed to export personal data on this site.".into()
        )
    );
    assert!(world.posts.reads.borrow().is_empty(), "no id is read");
    assert_eq!(world.requests().writes(), 0);

    // The erase screen's capabilities do not open the export screen.
    world.erase_screen();
    let refused = world.call(
        ADD,
        ME,
        &[],
        &[("type", s(EXPORT)), ("user", s("someone@example.test"))],
    );
    assert_eq!(refused.status, 403);

    // Signed out is 401 first.
    let signed_out = world.call(
        ADD,
        None,
        &[],
        &[("type", s(EXPORT)), ("user", s("someone@example.test"))],
    );
    assert_eq!(
        refusal(&signed_out),
        (
            401,
            "rest_not_logged_in".into(),
            "You are not currently logged in.".into()
        )
    );

    world.export_screen();
    let added = world.call(
        ADD,
        ME,
        &[],
        &[("type", s(EXPORT)), ("user", s("someone@example.test"))],
    );
    assert_eq!(added.status, 200, "{:?}", added.body);
}

/// Erase needs `erase_others_personal_data` and `delete_users`, with the erase screen's text.
#[test]
fn erase_needs_both_caps() {
    let world = Rc::new(World::new());
    let add = |world: &Rc<World>| {
        world.call(
            ADD,
            ME,
            &[],
            &[("type", s(ERASE)), ("user", s("someone@example.test"))],
        )
    };
    world.grant(&["erase_others_personal_data"]);
    assert_eq!(
        refusal(&add(&world)),
        (
            403,
            "privacy_requests_forbidden".into(),
            "Sorry, you are not allowed to erase personal data on this site.".into()
        )
    );

    let world = Rc::new(World::new());
    world.grant(&["delete_users", "export_others_personal_data"]);
    assert_eq!(add(&world).status, 403);
    assert_eq!(world.requests().writes(), 0);

    world.erase_screen();
    assert_eq!(add(&world).status, 200);
}

/// A Retry of an id that is no request: a user of either screen passes the check and is told by the route.
#[test]
fn retry_unknown_id_either_screen_passes() {
    for grant in [World::export_screen, World::erase_screen] {
        let world = Rc::new(World::new());
        grant(&world);
        // A post, but not a request.
        world.posts.add(9, "post", EXPORT);
        let reply = world.call(RETRY, ME, &[("id", Value::Int(9))], &[]);
        assert_eq!(
            refusal(&reply),
            (
                400,
                "privacy_request_invalid".into(),
                "Invalid personal data request.".into()
            )
        );
        assert_eq!(world.requests().writes(), 0);
    }
}

/// A Retry of an id that is no request, by a user of neither screen: the generic text.
#[test]
fn retry_unknown_id_neither_403_generic() {
    let world = Rc::new(World::new());
    // Only one of the erase screen's two capabilities.
    world.grant(&["erase_others_personal_data"]);
    let reply = world.call(RETRY, ME, &[("id", Value::Int(404))], &[]);
    assert_eq!(
        refusal(&reply),
        (
            403,
            "privacy_requests_forbidden".into(),
            "Sorry, you are not allowed to perform this action.".into()
        )
    );
    let signed_out = world.call(RETRY, None, &[("id", Value::Int(404))], &[]);
    assert_eq!(signed_out.status, 401);
}

/// A Retry without a type is checked for the type of the request it names (its `post_name`).
#[test]
fn retry_type_from_post_name() {
    let world = Rc::new(World::new());
    world.posts.add(7, "user_request", ERASE);
    world.export_screen();
    let refused = world.call(RETRY, ME, &[("id", Value::Int(7))], &[]);
    assert_eq!(
        refusal(&refused),
        (
            403,
            "privacy_requests_forbidden".into(),
            "Sorry, you are not allowed to erase personal data on this site.".into()
        )
    );
    assert_eq!(world.requests().writes(), 0);

    world.erase_screen();
    let retried = world.call(RETRY, ME, &[("id", Value::Int(7))], &[]);
    assert_eq!(retried.status, 200, "{:?}", retried.body);
    assert_eq!(*world.requests().resent.borrow(), vec![7]);
    assert_eq!(
        world.list.as_ref().unwrap().reads.borrow()[0].0.as_str(),
        ERASE
    );

    // A body's type wins: an export Retry of an erase request is refused by the ids check.
    world.export_screen();
    let mixed = world.call(RETRY, ME, &[("id", Value::Int(7))], &[("type", s(EXPORT))]);
    assert_eq!(refusal(&mixed).1, "privacy_request_invalid");
    assert_eq!(world.requests().resent.borrow().len(), 1);
}
