//! The request writes: Add (`wp_admin_privacy_add_request()`), the bulk actions
//! (`wp_admin_privacy_bulk_requests()`) and Retry (`wp_admin_privacy_retry_request()`), and their answer.

mod support;

use std::rc::Rc;

use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_privacy_contracts::PrivacyError;
use support::*;

fn ids(ids: &[i64]) -> Value {
    Value::List(ids.iter().map(|id| Value::Int(*id)).collect())
}

fn add(
    world: &Rc<World>,
    kind: &str,
    user: &str,
    confirm: bool,
) -> speedyspec_admin_contracts::AdminReply {
    world.call(
        ADD,
        ME,
        &[],
        &[
            ("type", s(kind)),
            ("user", s(user)),
            ("confirm", Value::Bool(confirm)),
        ],
    )
}

// ---- Add --------------------------------------------------------------------------------------------------------

/// A username is looked up by login, and the request made for its email address.
#[test]
fn add_by_login_resolves_email() {
    let world = Rc::new(World::new());
    world.export_screen();
    world
        .users
        .as_ref()
        .unwrap()
        .add("jane", "jane@example.test");
    let reply = add(&world, EXPORT, "  jane ", false);
    assert_eq!(
        *world.requests().created.borrow(),
        vec![(
            "jane@example.test".to_owned(),
            EXPORT.to_owned(),
            "confirmed".to_owned()
        )]
    );
    assert_eq!(
        notices(&reply),
        vec![(
            "success".into(),
            "username_or_email_for_privacy_request".into(),
            "Request added successfully.".into()
        )]
    );
    assert_eq!(*world.scope.runs.borrow(), vec!["privacy".to_owned()]);
}

/// An unknown username adds the error notice and creates nothing.
#[test]
fn add_unknown_login_notice_no_create() {
    let world = Rc::new(World::new());
    world.export_screen();
    let reply = add(&world, EXPORT, "nobody", true);
    assert_eq!(
        notices(&reply),
        vec![(
            "error".into(),
            "username_or_email_for_privacy_request".into(),
            "Unable to add this request. A valid email address or username must be supplied."
                .into()
        )]
    );
    assert_eq!(world.requests().writes(), 0);

    // `wp_create_user_request()`'s refusal is its notice; a falsy id is classic's text.
    *world.requests().create_refusal.borrow_mut() = Some(PrivacyError {
        code: "duplicate_request".into(),
        message:
            "An incomplete personal data export request for this email address already exists."
                .into(),
    });
    let refused = add(&world, EXPORT, "someone@example.test", true);
    assert_eq!(
        notices(&refused)[0].2,
        "An incomplete personal data export request for this email address already exists."
    );
    assert!(world.requests().sent.borrow().is_empty());
    *world.requests().create_refusal.borrow_mut() = None;
    world.requests().create_falsy.set(true);
    let falsy = add(&world, EXPORT, "someone@example.test", true);
    assert_eq!(
        notices(&falsy)[0].2,
        "Unable to initiate confirmation request."
    );
    assert!(world.requests().sent.borrow().is_empty());

    // Unbound, the privacy area answers 501 after the permission check.
    let world = Rc::new(World {
        requests: None,
        ..World::new()
    });
    assert_eq!(
        add(&world, EXPORT, "someone@example.test", true).status,
        403
    );
    world.export_screen();
    assert_eq!(
        area(&add(&world, EXPORT, "someone@example.test", true)),
        "privacy"
    );
}

/// A request the requester confirms is created pending and sent its confirmation.
#[test]
fn add_pending_sends_confirmation() {
    let world = Rc::new(World::new());
    world.erase_screen();
    let reply = add(&world, ERASE, "someone@example.test", true);
    assert_eq!(
        *world.requests().created.borrow(),
        vec![(
            "someone@example.test".to_owned(),
            ERASE.to_owned(),
            "pending".to_owned()
        )]
    );
    assert_eq!(*world.requests().sent.borrow(), vec![100]);
    assert_eq!(
        notices(&reply),
        vec![(
            "success".into(),
            "username_or_email_for_privacy_request".into(),
            "Confirmation request initiated successfully.".into()
        )]
    );
}

/// A request confirmed at once is sent nothing.
#[test]
fn add_confirmed_no_send() {
    let world = Rc::new(World::new());
    world.export_screen();
    // `confirm` defaults to false.
    let reply = world.call(
        ADD,
        ME,
        &[],
        &[("type", s(EXPORT)), ("user", s("someone@example.test"))],
    );
    assert_eq!(world.requests().created.borrow()[0].2, "confirmed");
    assert!(world.requests().sent.borrow().is_empty());
    assert_eq!(notices(&reply)[0].2, "Request added successfully.");
}

/// A type the privacy area does not list adds its notice and still goes on, as classic does.
#[test]
fn add_invalid_type_notice_then_continues() {
    let world = Rc::new(World::new());
    world.export_screen();
    *world.requests().types.borrow_mut() = vec![ERASE.into()];
    let reply = add(&world, EXPORT, "someone@example.test", false);
    assert_eq!(
        notices(&reply),
        vec![
            (
                "error".into(),
                "action_type".into(),
                "Invalid personal data action.".into()
            ),
            (
                "success".into(),
                "username_or_email_for_privacy_request".into(),
                "Request added successfully.".into()
            ),
        ]
    );
    assert_eq!(world.requests().created.borrow().len(), 1);
}

/// The route's arguments are checked before the permission: missing ones together, then refused ones.
#[test]
fn add_arguments_checked_first() {
    let world = Rc::new(World::new());
    let missing = world.call(ADD, None, &[], &[]);
    assert_eq!(
        refusal(&missing),
        (
            400,
            "rest_missing_callback_param".into(),
            "Missing parameter(s): type, user".into()
        )
    );
    let refused = world.call(
        ADD,
        None,
        &[],
        &[("type", s("delete_everything")), ("user", s("a@b.test"))],
    );
    assert_eq!(
        refusal(&refused),
        (
            400,
            "rest_invalid_param".into(),
            "Invalid parameter(s): type".into()
        )
    );
}

/// A port's failure inside the write is `privacy_write_failed`; a helper that dies inside it `privacy_write_died`.
#[test]
fn add_failures_belong_to_the_scope() {
    let world = Rc::new(World::new());
    world.export_screen();
    world.requests().fail.set(true);
    let failed = add(&world, EXPORT, "someone@example.test", false);
    assert_eq!(
        refusal(&failed),
        (
            500,
            "privacy_write_failed".into(),
            "An error has occurred. Please reload the page and try again.".into()
        )
    );
    world.requests().fail.set(false);
    *world.helpers.text_field_fails.borrow_mut() = Some(ShellFailure::Died {
        message: "<p>Stopped.</p>".into(),
        status: 500,
    });
    let died = add(&world, EXPORT, "someone@example.test", false);
    assert_eq!(refusal(&died).1, "privacy_write_died");
    assert!(
        world.helpers.failure.borrow().is_none(),
        "the scope took it"
    );
}

/// A sanitizer that dies inside Add stops it before the request is made: PHP never reaches
/// `wp_create_user_request()` with the fallback `''` (I1).
#[test]
fn add_sanitizer_die_creates_nothing() {
    for (failure, code) in [
        (
            ShellFailure::Died {
                message: "Stopped.".into(),
                status: 500,
            },
            "privacy_write_died",
        ),
        (
            ShellFailure::Thrown {
                detail: "TypeError".into(),
            },
            "privacy_write_failed",
        ),
    ] {
        let world = Rc::new(World::new());
        world.export_screen();
        *world.helpers.text_field_fails.borrow_mut() = Some(failure);
        let reply = add(&world, EXPORT, "someone@example.test", true);
        assert_eq!((refusal(&reply).0, refusal(&reply).1.as_str()), (500, code));
        assert!(world.requests().created.borrow().is_empty());
        assert!(world.requests().sent.borrow().is_empty());
    }
}

// ---- Bulk -------------------------------------------------------------------------------------------------------

/// An action outside resend, complete and delete is 400, before any id is read.
#[test]
fn bulk_unknown_action_400() {
    let world = Rc::new(World::new());
    world.export_screen();
    world.posts.add(5, "user_request", EXPORT);
    let reply = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(EXPORT)),
            ("action", s("purge")),
            ("ids", ids(&[5])),
        ],
    );
    assert_eq!(
        refusal(&reply),
        (
            400,
            "privacy_bulk_unknown".into(),
            "Invalid personal data action.".into()
        )
    );
    assert!(world.posts.reads.borrow().is_empty());
    assert!(world.scope.runs.borrow().is_empty());
}

/// A post that is no request, a request of the other type, an id that is no post, 0 or negative: the batch is
/// refused whole, with nothing written.
#[test]
fn bulk_mixed_ids_refused_nothing_changes() {
    let world = Rc::new(World::new());
    world.export_screen();
    world.posts.add(5, "user_request", EXPORT);
    world.posts.add(6, "user_request", ERASE);
    world.posts.add(7, "post", EXPORT);
    for (action, batch) in [
        ("resend", vec![5, 6]),
        ("complete", vec![5, 7]),
        ("delete", vec![5, 404]),
        ("delete", vec![5, 0]),
        ("resend", vec![-5, 5]),
    ] {
        let reply = world.call(
            BULK,
            ME,
            &[],
            &[
                ("type", s(EXPORT)),
                ("action", s(action)),
                ("ids", ids(&batch)),
            ],
        );
        assert_eq!(
            refusal(&reply),
            (
                400,
                "privacy_request_invalid".into(),
                "Invalid personal data request.".into()
            ),
            "{action} {batch:?}"
        );
    }
    assert_eq!(world.requests().writes(), 0);
    assert!(world.posts.deletes.borrow().is_empty());
    assert!(world.scope.runs.borrow().is_empty());
    assert!(world.list.as_ref().unwrap().reads.borrow().is_empty());

    // No ids answers the list, running nothing.
    let none = world.call(
        BULK,
        ME,
        &[],
        &[("type", s(EXPORT)), ("action", s("resend"))],
    );
    assert!(notices(&none).is_empty());
    assert!(world.scope.runs.borrow().is_empty());

    // Valid ids, repeated, run once each, in order.
    world.posts.add(8, "user_request", EXPORT);
    let resent = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(EXPORT)),
            ("action", s("resend")),
            (
                "ids",
                Value::List(vec![Value::Int(8), s("5"), Value::Int(8)]),
            ),
        ],
    );
    assert_eq!(*world.requests().resent.borrow(), vec![8, 5]);
    assert_eq!(
        notices(&resent),
        vec![(
            "success".into(),
            "bulk_action".into(),
            "2 confirmation requests re-sent successfully.".into()
        )]
    );
}

/// Delete needs posts only: it works while the privacy area is unbound, counting what failed.
#[test]
fn bulk_delete_works_without_privacy_area() {
    let world = Rc::new(World {
        requests: None,
        ..World::new()
    });
    world.erase_screen();
    for id in [5, 6, 7] {
        world.posts.add(id, "user_request", ERASE);
    }
    world.posts.refuse_delete.borrow_mut().insert(7);
    let reply = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(ERASE)),
            ("action", s("delete")),
            ("ids", ids(&[5, 6, 7])),
        ],
    );
    assert_eq!(
        *world.posts.deletes.borrow(),
        vec![(5, true), (6, true), (7, true)]
    );
    assert_eq!(
        notices(&reply),
        vec![
            (
                "error".into(),
                "bulk_action".into(),
                "1 request failed to delete.".into()
            ),
            (
                "success".into(),
                "bulk_action".into(),
                "2 requests deleted successfully.".into()
            ),
        ]
    );
    assert_eq!(*world.scope.runs.borrow(), vec!["privacy".to_owned()]);

    // Without post writes, delete is 501 `posts`, after the checks.
    world.post_writes_bound.set(false);
    world.posts.add(9, "user_request", ERASE);
    let unbound = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(ERASE)),
            ("action", s("delete")),
            ("ids", ids(&[9])),
        ],
    );
    assert_eq!(area(&unbound), "posts");
}

/// Resend and complete need the privacy area: unbound, 501 `privacy`, after the permission and the ids.
#[test]
fn bulk_complete_unbound_501() {
    let world = Rc::new(World {
        requests: None,
        ..World::new()
    });
    world.posts.add(5, "user_request", EXPORT);
    let body = [
        ("type", s(EXPORT)),
        ("action", s("complete")),
        ("ids", ids(&[5])),
    ];
    assert_eq!(world.call(BULK, ME, &[], &body).status, 403);
    world.export_screen();
    assert_eq!(area(&world.call(BULK, ME, &[], &body)), "privacy");
    let wrong = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(EXPORT)),
            ("action", s("complete")),
            ("ids", ids(&[6])),
        ],
    );
    assert_eq!(refusal(&wrong).1, "privacy_request_invalid");

    // Bound: complete always gives its notice, counting only those completed.
    let world = Rc::new(World::new());
    world.export_screen();
    world.posts.add(5, "user_request", EXPORT);
    world.posts.add(6, "user_request", EXPORT);
    world.requests().refused.borrow_mut().insert(6);
    let reply = world.call(
        BULK,
        ME,
        &[],
        &[
            ("type", s(EXPORT)),
            ("action", s("complete")),
            ("ids", ids(&[5, 6])),
        ],
    );
    assert_eq!(*world.requests().completed.borrow(), vec![5, 6]);
    assert_eq!(
        notices(&reply),
        vec![(
            "success".into(),
            "bulk_action".into(),
            "1 request marked as complete.".into()
        )]
    );
}

// ---- Retry and the answer ---------------------------------------------------------------------------------------

/// Retry's one notice: success, or the resend's error text.
#[test]
fn retry_notice_success_and_error() {
    let world = Rc::new(World::new());
    world.export_screen();
    world.posts.add(5, "user_request", EXPORT);
    let sent = world.call(RETRY, ME, &[("id", Value::Int(5))], &[("type", s(EXPORT))]);
    assert_eq!(
        notices(&sent),
        vec![(
            "success".into(),
            "privacy_action_email_retry".into(),
            "Confirmation request sent again successfully.".into()
        )]
    );
    world.requests().refused.borrow_mut().insert(5);
    let failed = world.call(RETRY, ME, &[("id", Value::Int(5))], &[]);
    assert_eq!(
        notices(&failed),
        vec![(
            "error".into(),
            "privacy_action_email_retry".into(),
            "Request 5 could not be sent.".into()
        )]
    );
    assert_eq!(*world.requests().resent.borrow(), vec![5, 5]);

    // Unbound, Retry is 501 `privacy` once permitted.
    let world = Rc::new(World {
        requests: None,
        ..World::new()
    });
    world.export_screen();
    world.posts.add(5, "user_request", EXPORT);
    assert_eq!(
        area(&world.call(RETRY, ME, &[("id", Value::Int(5))], &[])),
        "privacy"
    );
}

/// A notice's markup is cut to the inline subset; the list is read for the query given.
#[test]
fn answer_markup_inline() {
    let world = Rc::new(World::new());
    world.export_screen();
    *world.requests().create_refusal.borrow_mut() = Some(PrivacyError {
        code: "invalid".into(),
        message: "<strong>No</strong><script>x</script>".into(),
    });
    let reply = world.call(
        ADD,
        ME,
        &[],
        &[
            ("type", s(EXPORT)),
            ("user", s("someone@example.test")),
            (
                "query",
                Value::map([
                    ("filter-status", s("request-pending")),
                    ("paged", Value::Int(2)),
                    ("nested", Value::List(vec![])),
                ]),
            ),
        ],
    );
    assert_eq!(notices(&reply)[0].2, "<strong>No</strong>x");
    let list = reply.body.get("list").expect("a list");
    assert_eq!(list.get("type"), Some(&s(EXPORT)));
    assert_eq!(
        list.get("query"),
        Some(&Value::map([
            ("filter-status", s("request-pending")),
            ("paged", s("2")),
        ]))
    );
    assert!(reply.body.get("unavailable").is_none());
}

/// Without the list port the answer's list is null, and `privacy-list` is unavailable.
#[test]
fn answer_list_unbound_null_and_unavailable() {
    let world = Rc::new(World {
        list: None,
        ..World::new()
    });
    world.export_screen();
    let reply = add(&world, EXPORT, "someone@example.test", false);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body.get("list"), Some(&Value::Null));
    assert_eq!(
        reply.body.get("unavailable"),
        Some(&Value::List(vec![s("privacy-list")]))
    );
    assert_eq!(notices(&reply).len(), 1);
}

// ---- A post that cannot be read -----------------------------------------------------------------------------------

/// A Retry without a type whose request cannot be read is 500, never the client's 400; signed out is 401 first.
#[test]
fn retry_post_read_failure_500() {
    let world = Rc::new(World::new());
    world.export_screen();
    world.posts.add(5, "user_request", EXPORT);
    world.posts.fail.set(true);
    let signed_out = world.call(RETRY, None, &[("id", Value::Int(5))], &[]);
    assert_eq!(refusal(&signed_out).0, 401);
    let failed = world.call(RETRY, ME, &[("id", Value::Int(5))], &[]);
    assert_eq!(
        refusal(&failed),
        (
            500,
            "ss_admin_error".into(),
            "The request could not be processed.".into()
        )
    );
    // With a type, the ids check meets the same failure and answers the same.
    let typed = world.call(RETRY, ME, &[("id", Value::Int(5))], &[("type", s(EXPORT))]);
    assert_eq!(refusal(&typed).0, 500);
    assert_eq!(world.requests().writes(), 0);
    assert!(world.scope.runs.borrow().is_empty());
}

/// A bulk action whose requests cannot be read is 500, with nothing written.
#[test]
fn bulk_post_read_failure_500() {
    let world = Rc::new(World::new());
    world.erase_screen();
    world.posts.add(5, "user_request", ERASE);
    world.posts.fail.set(true);
    for action in ["resend", "complete", "delete"] {
        let reply = world.call(
            BULK,
            ME,
            &[],
            &[
                ("type", s(ERASE)),
                ("action", s(action)),
                ("ids", ids(&[5])),
            ],
        );
        assert_eq!(refusal(&reply).1, "ss_admin_error", "{action}");
        assert_eq!(reply.status, 500);
    }
    assert_eq!(world.requests().writes(), 0);
    assert!(world.posts.deletes.borrow().is_empty());
    assert!(world.scope.runs.borrow().is_empty());
}

// ---- The posts area unbound ---------------------------------------------------------------------------------------

/// Without the posts area no request can be read: Retry and the bulk actions that name ids answer 501 `posts`, after
/// the permission check (a refused caller still gets 403); a bulk without ids reads nothing and still answers.
#[test]
fn posts_unbound_501_after_the_permission() {
    let world = Rc::new(World::new());
    world.posts_bound.set(false);
    let retry = [("id", Value::Int(5))];
    let typed = [("type", s(EXPORT))];
    let bulk = |action: &str, list: &[i64]| {
        vec![
            ("type", s(EXPORT)),
            ("action", s(action)),
            ("ids", ids(list)),
        ]
    };
    // Refused first.
    assert_eq!(world.call(RETRY, ME, &retry, &typed).status, 403);
    assert_eq!(world.call(BULK, ME, &[], &bulk("resend", &[5])).status, 403);
    world.export_screen();
    // Retry with a type, and without one (the type is read from the request).
    assert_eq!(area(&world.call(RETRY, ME, &retry, &typed)), "posts");
    assert_eq!(area(&world.call(RETRY, ME, &retry, &[])), "posts");
    // Every bulk action with ids.
    for action in ["resend", "complete", "delete"] {
        assert_eq!(
            area(&world.call(BULK, ME, &[], &bulk(action, &[5]))),
            "posts",
            "{action}"
        );
    }
    // Nothing was written.
    assert!(world.scope.runs.borrow().is_empty());
    assert!(world.posts.deletes.borrow().is_empty());
    // No ids: nothing is read, the list answers.
    assert_eq!(world.call(BULK, ME, &[], &bulk("resend", &[])).status, 200);
}

/// Untyped Retry with the type unreadable (posts unbound, or the read fails): the check that needs no type answers
/// first, as `permissions_check()` with no type: signed out 401, a user of neither screen 403 (I2).
#[test]
fn retry_untyped_unreadable_type_refused_before_501_or_500() {
    let retry = [("id", Value::Int(5))];
    let world = Rc::new(World::new());
    world.posts_bound.set(false);
    assert_eq!(refusal(&world.call(RETRY, None, &retry, &[])).0, 401);
    assert_eq!(
        refusal(&world.call(RETRY, ME, &retry, &[])),
        (
            403,
            "privacy_requests_forbidden".into(),
            "Sorry, you are not allowed to perform this action.".into()
        )
    );
    world.export_screen();
    assert_eq!(area(&world.call(RETRY, ME, &retry, &[])), "posts");

    let world = Rc::new(World::new());
    world.posts.add(5, "user_request", EXPORT);
    world.posts.fail.set(true);
    assert_eq!(refusal(&world.call(RETRY, ME, &retry, &[])).0, 403);
    world.erase_screen();
    assert_eq!(refusal(&world.call(RETRY, ME, &retry, &[])).0, 500);
    assert!(world.scope.runs.borrow().is_empty());
}
