//! The replay service: entries applied per user, as of their corrected time, merged field by field, held for
//! review on conflict, idempotent by id.

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::RouteRegistry;
use speedyspec_admin_journal::{Resolution, ResolveError};
use speedyspec_admin_journal_contracts::{
    AdminClock, CLAIM_TTL_SECS, EntryStatus, PURGE_LIMIT, RETENTION_SECS, ReviewMode, StoredEntry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

use support::*;

/// A note entry whose `title` conflicts: Alice saw "Hello", someone saved "Other", Alice wrote "Mine".
fn held_conflict(w: &World, n: u32) -> speedyspec_admin_journal_contracts::EntryResult {
    w.set_note(7, "Other", "one\ntwo\nthree\n");
    let result = w.apply_one(
        ALICE,
        note_entry(
            n,
            7,
            Value::map([("title", s("Mine"))]),
            Some(Value::map([("title", s("Hello"))])),
        ),
    );
    assert_eq!(result.status, EntryStatus::NeedsReview);
    result
}

fn status_of(w: &World, n: u32) -> Option<EntryStatus> {
    w.store.row(&id(n)).map(|row| row.status)
}

#[test]
fn applies_clean_entry() {
    let w = World::new();
    let result = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            body("Hi", "one\ntwo\nthree\n"),
            Some(body("Hello", "one\ntwo\nthree\n")),
        ),
    );
    assert_eq!(result.status, EntryStatus::Applied);
    assert_eq!(result.id, id(1));
    assert_eq!(result.as_of_ms, RECEIVED - 60_000);
    assert_eq!(result.result.as_ref().unwrap().status, 200);
    assert_eq!(result.diff, None);
    assert_eq!(result.error, None);
    assert_eq!(w.note(7).title, "Hi");
    assert_eq!(w.transaction.events(), vec!["begin", "commit"]);
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.status, EntryStatus::Applied);
    assert_eq!(row.result, Some(result));
    let call = w.runner.calls.borrow()[0].clone();
    assert_eq!(call.user, Some(ALICE));
    assert_eq!(call.method, RestMethod::Post);
    assert!(call.headers.is_empty() && call.raw_body.is_empty());
}

#[test]
fn applies_entry_without_base() {
    let w = World::new();
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "new\n"), None));
    assert_eq!(result.status, EntryStatus::Applied);
    assert_eq!(w.note(7).content, "new\n");
}

#[test]
fn merges_other_fields_kept() {
    let w = World::new();
    // Someone renamed the note while Alice, offline, edited only its content.
    w.set_note(7, "Renamed", "one\ntwo\nthree\n");
    let result = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            body("Hello", "one\n2\nthree\n"),
            Some(Value::map([("content", s("one\ntwo\nthree\n"))])),
        ),
    );
    assert_eq!(result.status, EntryStatus::Applied);
    assert_eq!(w.note(7).title, "Renamed");
    assert_eq!(w.note(7).content, "one\n2\nthree\n");
}

#[test]
fn unchanged_base_field_takes_current() {
    let w = World::new();
    // Alice's form sent the title she saw unchanged; someone renamed the note meanwhile.
    w.set_note(7, "Renamed", "one\ntwo\nthree\n");
    let result = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            body("Hello", "one\n2\nthree\n"),
            Some(body("Hello", "one\ntwo\nthree\n")),
        ),
    );
    assert_eq!(result.status, EntryStatus::Merged);
    assert_eq!(w.note(7).title, "Renamed");
    assert_eq!(w.note(7).content, "one\n2\nthree\n");
}

#[test]
fn merged_status_with_diff() {
    let w = World::new();
    w.set_note(7, "Hello", "ONE\ntwo\nthree\n");
    let result = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            Value::map([("content", s("one\ntwo\nTHREE\n"))]),
            Some(Value::map([("content", s("one\ntwo\nthree\n"))])),
        ),
    );
    assert_eq!(result.status, EntryStatus::Merged);
    assert_eq!(w.note(7).content, "ONE\ntwo\nTHREE\n");
    let diff = result
        .diff
        .as_ref()
        .expect("a merged entry reports its diff");
    assert_eq!(diff.len(), 1);
    assert_eq!(diff[0].name, "content");
    assert_eq!(diff[0].merged, Some(s("ONE\ntwo\nTHREE\n")));
    assert!(!diff[0].conflict);
    assert!(diff[0].hunks.is_some());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Merged));
}

#[test]
fn conflict_held_with_diff_nothing_saved() {
    let w = World::new();
    let result = held_conflict(&w, 1);
    let diff = result.diff.as_ref().unwrap();
    assert_eq!(diff.len(), 1);
    assert!(diff[0].conflict);
    assert_eq!(diff[0].current, s("Other"));
    assert_eq!(diff[0].offline, s("Mine"));
    assert_eq!(result.result, None);
    assert_eq!(w.note(7).title, "Other");
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(w.transaction.events(), vec!["begin", "commit"]);
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.status, EntryStatus::NeedsReview);
    assert_eq!(row.result.unwrap().diff, result.diff);
}

#[test]
fn review_always_holds_clean() {
    let w = World::new();
    let mut entry = note_entry(
        1,
        7,
        Value::map([("title", s("Hi"))]),
        Some(Value::map([("title", s("Hello"))])),
    );
    entry.review = ReviewMode::Always;
    let result = w.apply_one(ALICE, entry);
    assert_eq!(result.status, EntryStatus::NeedsReview);
    let diff = result.diff.unwrap();
    assert!(!diff[0].conflict);
    assert_eq!(diff[0].merged, Some(s("Hi")));
    assert_eq!(w.note(7).title, "Hello");
    assert!(w.runner.calls.borrow().is_empty());
}

#[test]
fn duplicate_returns_stored_result() {
    let w = World::new();
    let entry = note_entry(1, 7, body("Hi", "x\n"), None);
    let first = w.apply_one(ALICE, entry.clone());
    let second = w.apply_one(ALICE, entry);
    assert_eq!(first.status, EntryStatus::Applied);
    assert_eq!(second.status, EntryStatus::Duplicate);
    assert_eq!(second.result, first.result);
    assert_eq!(second.as_of_ms, first.as_of_ms);
    assert_eq!(w.note_route.runs.borrow().len(), 1);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Applied));
}

fn applying_row(w: &World, n: u32, user: u64, updated_ms: i64) {
    w.store.put(StoredEntry {
        entry: note_entry(n, 7, body("Hi", "x\n"), None),
        user,
        as_of_ms: RECEIVED - 60_000,
        status: EntryStatus::Applying,
        result: None,
        received_ms: updated_ms,
        updated_ms,
    });
}

#[test]
fn duplicate_while_applying() {
    let w = World::new();
    applying_row(&w, 1, ALICE, RECEIVED - 1_000);
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Duplicate);
    assert_eq!(
        code(&result).as_deref(),
        Some("ss_admin_journal_in_progress")
    );
    assert_eq!(error_status(&result), Some(409));
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Applying));
}

#[test]
fn stale_claim_reclaimed() {
    let w = World::new();
    applying_row(&w, 1, ALICE, RECEIVED - (CLAIM_TTL_SECS + 1) * 1000);
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Applied);
    assert_eq!(w.note(7).title, "Hi");
}

#[test]
fn id_taken_hides_other_user() {
    let w = World::new();
    let bobs = w.apply_one(BOB, note_entry(1, 7, body("Bob", "bob\n"), None));
    assert_eq!(bobs.status, EntryStatus::Applied);
    let alices = w.apply_one(ALICE, note_entry(1, 7, body("Alice", "alice\n"), None));
    assert_eq!(alices.status, EntryStatus::Failed);
    assert_eq!(code(&alices).as_deref(), Some("ss_admin_journal_id_taken"));
    assert_eq!(error_status(&alices), Some(409));
    assert_eq!(alices.result, None);
    assert_eq!(alices.diff, None);
    assert_eq!(w.note(7).title, "Bob");
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.user, BOB);
    assert_eq!(row.result, Some(bobs));
}

#[test]
fn order_by_as_of_then_id() {
    let w = World::new();
    let results = w.apply(
        ALICE,
        vec![
            entry_titled(5, "five", 60_000),
            entry_titled(4, "four", 30_000),
            entry_titled(3, "three", 30_000),
        ],
    );
    let titles: Vec<String> = w
        .runner
        .calls
        .borrow()
        .iter()
        .map(|call| match call.body.get("title") {
            Some(Value::String(title)) => title.clone(),
            _ => String::new(),
        })
        .collect();
    assert_eq!(titles, vec!["five", "three", "four"]);
    let ids: Vec<_> = results.iter().map(|r| r.id.clone()).collect();
    assert_eq!(ids, vec![id(5), id(4), id(3)], "results in request order");
    assert_eq!(w.note(7).title, "four");
}

fn entry_titled(
    n: u32,
    title: &str,
    ago_ms: i64,
) -> speedyspec_admin_journal_contracts::JournalEntry {
    let mut entry = note_entry(n, 7, Value::map([("title", s(title))]), None);
    entry.created_at_ms = RECEIVED - ago_ms;
    entry
}

#[test]
fn permission_checked_now() {
    let w = World::new();
    w.identity.revoke(ALICE, "edit_posts");
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("rest_forbidden"));
    assert_eq!(error_status(&result), Some(403));
    assert_eq!(w.note(7).title, "Hello");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
    assert_eq!(w.transaction.events(), vec!["begin", "rollback"]);
}

#[test]
fn unavailable_refused_and_held() {
    let w = World::new();
    w.note_route.mode.set(Mode::Unavailable);
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_unavailable"));
    assert_eq!(error_status(&result), Some(501));
    assert_eq!(w.note(7).title, "Hello");
    assert_eq!(w.flushes.get(), 1);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Refused));
    assert!(EntryStatus::Refused.is_held());
}

#[test]
fn refused_retried_on_resend() {
    let w = World::new();
    w.note_route.mode.set(Mode::Unavailable);
    let entry = note_entry(1, 7, body("Hi", "x\n"), None);
    assert_eq!(
        w.apply_one(ALICE, entry.clone()).status,
        EntryStatus::Refused
    );
    w.note_route.mode.set(Mode::Normal);
    let result = w.apply_one(ALICE, entry);
    assert_eq!(result.status, EntryStatus::Applied);
    assert_eq!(w.note(7).title, "Hi");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Applied));
}

#[test]
fn resend_refused_reclaims_once() {
    let w = World::new();
    w.note_route.mode.set(Mode::Unavailable);
    let entry = note_entry(1, 7, body("Hi", "x\n"), None);
    assert_eq!(
        w.apply_one(ALICE, entry.clone()).status,
        EntryStatus::Refused
    );
    w.note_route.mode.set(Mode::Normal);
    // A second resend arrives while the first is running.
    let inner = Rc::new(RefCell::new(None));
    {
        let (replay, entry, inner) = (w.replay.clone(), entry.clone(), inner.clone());
        *w.note_route.during.borrow_mut() = Some(Box::new(move || {
            *inner.borrow_mut() = Some(replay.apply(ALICE, vec![entry], RECEIVED));
        }));
    }
    let outer = w.apply_one(ALICE, entry);
    assert_eq!(outer.status, EntryStatus::Applied);
    let inner = inner.borrow_mut().take().unwrap().remove(0);
    assert_eq!(inner.status, EntryStatus::Duplicate);
    assert_eq!(
        code(&inner).as_deref(),
        Some("ss_admin_journal_in_progress")
    );
    // Once refused, once applied: the inner resend never ran the route.
    assert_eq!(w.note_route.runs.borrow().len(), 2);
}

#[test]
fn unknown_route_refused() {
    let w = World::new();
    let result = w.apply_one(
        ALICE,
        entry(
            1,
            "ss-admin-api/test-nowhere",
            Value::map([("a", s("b"))]),
            1_000,
        ),
    );
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_unavailable"));
    assert_eq!(error_status(&result), Some(501));
    let area = result
        .error
        .as_ref()
        .unwrap()
        .get("data")
        .unwrap()
        .get("area");
    assert_eq!(area, Some(&s("route")));
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Refused));
}

fn assert_never_replayed(name: &str) {
    let w = World::new();
    let sent = entry(1, name, Value::map([("a", s("b"))]), 1_000);
    let result = w.apply_one(ALICE, sent.clone());
    assert_eq!(result.status, EntryStatus::Failed, "{name}");
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_route"));
    assert_eq!(error_status(&result), Some(400));
    assert!(w.runner.calls.borrow().is_empty());
    assert!(w.transaction.events().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
    let again = w.apply_one(ALICE, sent);
    assert_eq!(again.status, EntryStatus::Duplicate);
    assert_eq!(again.error, result.error);
}

#[test]
fn journal_route_never_replayed() {
    assert_never_replayed("ss-admin-api/journal");
    assert_never_replayed("ss-admin-api/journal-resolve");
    assert_never_replayed("ss-admin-api/journal-discard");
}

#[test]
fn session_route_never_replayed() {
    assert_never_replayed("ss-admin-api/session");
    assert_never_replayed("ss-admin-api/session-refresh");
}

#[test]
fn get_entry_read_only() {
    let w = World::new();
    let only_get = w.apply_one(ALICE, entry(1, READ, Value::map([("a", s("b"))]), 1_000));
    assert_eq!(only_get.status, EntryStatus::Failed);
    assert_eq!(
        code(&only_get).as_deref(),
        Some("ss_admin_journal_read_only")
    );
    assert_eq!(error_status(&only_get), Some(400));
    let mut explicit = note_entry(2, 7, body("Hi", "x\n"), None);
    explicit.params.method = Some(RestMethod::Get);
    let explicit = w.apply_one(ALICE, explicit);
    assert_eq!(
        code(&explicit).as_deref(),
        Some("ss_admin_journal_read_only")
    );
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
    assert_eq!(status_of(&w, 2), Some(EntryStatus::Failed));
}

#[test]
fn default_method_is_first_write_method() {
    let w = World::new();
    let result = w.apply_one(ALICE, entry(1, PLAIN, Value::map([("a", s("b"))]), 1_000));
    assert_eq!(result.status, EntryStatus::Applied);
    assert_eq!(w.runner.calls.borrow()[0].method, RestMethod::Put);
}

#[test]
fn expired_entry_failed() {
    let w = World::new();
    let result = w.apply_one(
        ALICE,
        entry(1, NOTE, body("Hi", "x\n"), RETENTION_SECS * 1000 + 1),
    );
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_expired"));
    assert_eq!(error_status(&result), Some(400));
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
}

#[test]
fn resource_mismatch_failed() {
    let w = World::new();
    let mut sent = note_entry(
        1,
        7,
        Value::map([("title", s("Hi"))]),
        Some(Value::map([("title", s("Hello"))])),
    );
    sent.base.as_mut().unwrap().resource = "note:8".into();
    let result = w.apply_one(ALICE, sent);
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_resource"));
    assert_eq!(error_status(&result), Some(400));
    assert_eq!(w.note(7).title, "Hello");
    assert_eq!(w.transaction.events(), vec!["begin", "rollback"]);
}

#[test]
fn base_field_missing_from_body_invalid() {
    let w = World::new();
    let result = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            Value::map([("content", s("x\n"))]),
            Some(Value::map([("title", s("Hello"))])),
        ),
    );
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_invalid"));
    assert_eq!(error_status(&result), Some(400));
    assert!(w.runner.calls.borrow().is_empty());
}

#[test]
fn unmergeable_refused() {
    let w = World::new();
    let mut sent = entry(1, PLAIN, Value::map([("a", s("b"))]), 1_000);
    sent.base = Some(speedyspec_admin_journal_contracts::EntryBase {
        resource: "plain".into(),
        fields: BTreeMap::from([("a".to_string(), s("a"))]),
    });
    let result = w.apply_one(ALICE, sent);
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(
        code(&result).as_deref(),
        Some("ss_admin_journal_unmergeable")
    );
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Refused));
    assert_eq!(w.transaction.events(), vec!["begin", "rollback"]);
}

#[test]
fn failure_rolls_back_and_flushes() {
    let w = World::new();
    w.note_route.mode.set(Mode::FailAfterWrite);
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("note_broken"));
    assert_eq!(error_status(&result), Some(500));
    assert_eq!(result.result.as_ref().map(|r| r.status), Some(500));
    assert_eq!(
        w.note(7).title,
        "Hello",
        "the half-made write is rolled back"
    );
    assert_eq!(w.flushes.get(), 1);
    assert_eq!(w.transaction.events(), vec!["begin", "rollback"]);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
}

#[test]
fn panic_rolls_back_next_entry_runs() {
    let w = World::new();
    w.note_route.mode.set(Mode::Panic);
    let results = w.apply(
        ALICE,
        vec![
            note_entry(1, 7, body("Hi", "x\n"), None),
            entry(2, PLAIN, Value::map([("a", s("b"))]), 1_000),
        ],
    );
    assert_eq!(results[0].status, EntryStatus::Failed);
    assert_eq!(code(&results[0]).as_deref(), Some("ss_admin_journal_panic"));
    assert_eq!(error_status(&results[0]), Some(500));
    assert_eq!(results[1].status, EntryStatus::Applied);
    assert_eq!(w.note(7).title, "Hello");
    assert_eq!(w.flushes.get(), 1);
    assert_eq!(
        w.transaction.events(),
        vec!["begin", "rollback", "begin", "commit"]
    );
    assert_eq!(w.clock.as_of_ms(), None, "the as-of scope ended");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
}

#[test]
fn as_of_seen_by_route() {
    let w = World::new();
    let mut sent = note_entry(1, 7, body("Hi", "x\n"), None);
    // The client's clock ran 10 s slow.
    sent.client_now_ms = RECEIVED - 10_000;
    let result = w.apply_one(ALICE, sent);
    assert_eq!(result.as_of_ms, RECEIVED - 50_000);
    assert_eq!(w.note_route.runs.borrow()[0].1, RECEIVED - 50_000);
    assert_eq!(w.clock.as_of_ms(), None);
    assert_eq!(w.clock.now_ms(), RECEIVED + 5_000);
}

#[test]
fn resolve_accept_merge() {
    let w = World::new();
    let mut sent = note_entry(
        1,
        7,
        Value::map([("content", s("one\ntwo\nTHREE\n"))]),
        Some(Value::map([("content", s("one\ntwo\nthree\n"))])),
    );
    sent.review = ReviewMode::Always;
    w.set_note(7, "Hello", "ONE\ntwo\nthree\n");
    assert_eq!(w.apply_one(ALICE, sent).status, EntryStatus::NeedsReview);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::AcceptMerge)
        .unwrap();
    assert_eq!(result.status, EntryStatus::Merged);
    assert_eq!(result.as_of_ms, RECEIVED - 60_000);
    assert_eq!(w.note(7).content, "ONE\ntwo\nTHREE\n");
    assert_eq!(w.note_route.runs.borrow()[0].1, RECEIVED - 60_000);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Merged));
}

#[test]
fn resolve_conflict_409() {
    let w = World::new();
    held_conflict(&w, 1);
    let err = w
        .replay
        .resolve(ALICE, &id(1), Resolution::AcceptMerge)
        .unwrap_err();
    assert_eq!(err, ResolveError::Conflict);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::NeedsReview));
    assert_eq!(w.note(7).title, "Other");
    assert!(w.runner.calls.borrow().is_empty());
}

#[test]
fn resolve_values_override() {
    let w = World::new();
    held_conflict(&w, 1);
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::Merged);
    assert_eq!(w.note(7).title, "Chosen");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Merged));
}

#[test]
fn resolve_unresolved_400() {
    let w = World::new();
    held_conflict(&w, 1);
    let values = BTreeMap::from([("content".to_string(), s("x\n"))]);
    let err = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap_err();
    assert_eq!(err, ResolveError::Unresolved(vec!["title".to_string()]));
    assert_eq!(status_of(&w, 1), Some(EntryStatus::NeedsReview));
    assert!(w.runner.calls.borrow().is_empty());
}

#[test]
fn resolve_stale_current_rediffs() {
    let w = World::new();
    held_conflict(&w, 1);
    w.set_note(7, "Third", "one\ntwo\nthree\n");
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    let diff = result.diff.clone().unwrap();
    assert_eq!(diff[0].current, s("Third"));
    assert!(diff[0].conflict);
    assert_eq!(w.note(7).title, "Third");
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.status, EntryStatus::NeedsReview);
    assert_eq!(row.result.unwrap().diff, Some(diff));
}

#[test]
fn resolve_other_user_404() {
    let w = World::new();
    held_conflict(&w, 1);
    assert_eq!(
        w.replay
            .resolve(BOB, &id(1), Resolution::AcceptMerge)
            .unwrap_err(),
        ResolveError::NotFound
    );
    assert_eq!(
        w.replay.discard(BOB, &id(1)).unwrap_err(),
        ResolveError::NotFound
    );
    assert_eq!(
        w.replay
            .resolve(ALICE, &id(9), Resolution::AcceptMerge)
            .unwrap_err(),
        ResolveError::NotFound
    );
    w.apply_one(ALICE, note_entry(2, 7, body("Hi", "x\n"), None));
    assert_eq!(
        w.replay
            .resolve(ALICE, &id(2), Resolution::AcceptMerge)
            .unwrap_err(),
        ResolveError::NotFound,
        "an applied entry is not held"
    );
    assert_eq!(status_of(&w, 1), Some(EntryStatus::NeedsReview));
}

#[test]
fn resolve_rechecks_permission() {
    let w = World::new();
    held_conflict(&w, 1);
    w.identity.revoke(ALICE, "edit_posts");
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("rest_forbidden"));
    assert_eq!(error_status(&result), Some(403));
    assert_eq!(w.note(7).title, "Other");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
}

#[test]
fn resolve_twice_applies_once() {
    let w = World::new();
    held_conflict(&w, 1);
    let inner = Rc::new(RefCell::new(None));
    {
        let (replay, inner) = (w.replay.clone(), inner.clone());
        *w.note_route.during.borrow_mut() = Some(Box::new(move || {
            let values = BTreeMap::from([("title".to_string(), s("Second"))]);
            *inner.borrow_mut() = Some(replay.resolve(ALICE, &id(1), Resolution::Values(values)));
        }));
    }
    let values = BTreeMap::from([("title".to_string(), s("First"))]);
    let outer = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(outer.status, EntryStatus::Merged);
    assert_eq!(
        inner.borrow_mut().take().unwrap().unwrap_err(),
        ResolveError::InProgress
    );
    assert_eq!(w.note_route.runs.borrow().len(), 1);
    assert_eq!(w.note(7).title, "First");
}

#[test]
fn discard_then_resend_duplicate() {
    let w = World::new();
    let held = held_conflict(&w, 1);
    let discarded = w.replay.discard(ALICE, &id(1)).unwrap();
    assert_eq!(discarded.id, id(1));
    assert_eq!(discarded.status, EntryStatus::Discarded);
    assert_eq!(discarded.diff, None);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Discarded));
    let again = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            Value::map([("title", s("Mine"))]),
            Some(Value::map([("title", s("Hello"))])),
        ),
    );
    assert_eq!(again.status, EntryStatus::Duplicate);
    assert_eq!(again.diff, held.diff);
    assert_eq!(w.note(7).title, "Other");
    assert_eq!(
        w.replay.discard(ALICE, &id(1)).unwrap_err(),
        ResolveError::NotFound
    );
}

#[test]
fn purge_called_once_per_batch() {
    let w = World::new();
    w.apply(
        ALICE,
        vec![
            entry_titled(1, "a", 3_000),
            entry_titled(2, "b", 2_000),
            entry_titled(3, "c", 1_000),
        ],
    );
    assert_eq!(
        *w.store.purges.borrow(),
        vec![(RECEIVED - RETENTION_SECS * 1000, PURGE_LIMIT)]
    );
}

fn error_fields(result: &speedyspec_admin_journal_contracts::EntryResult) -> Option<Value> {
    result.error.as_ref()?.get("data")?.get("fields").cloned()
}

#[test]
fn base_field_missing_from_source_fails() {
    let w = World::new();
    // The offline edit left `tag` as the client saw it, but the source cannot read `tag`: never merge against an
    // absent value.
    let result = w.apply_one(
        ALICE,
        note_entry(
            1,
            7,
            Value::map([("title", s("Hi")), ("tag", s("x")), ("a", s("y"))]),
            Some(Value::map([
                ("title", s("Hello")),
                ("tag", s("x")),
                ("a", s("y")),
            ])),
        ),
    );
    assert_eq!(result.status, EntryStatus::Failed);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_resource"));
    assert_eq!(error_status(&result), Some(400));
    assert_eq!(
        error_fields(&result),
        Some(Value::List(vec![s("a"), s("tag")])),
        "the missing names, sorted"
    );
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(w.note(7).title, "Hello");
    assert_eq!(w.transaction.events(), vec!["begin", "rollback"]);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Failed));
}

#[test]
fn resolve_source_missing_keeps_held() {
    let w = World::new();
    let held = held_conflict(&w, 1);
    // The note is gone: the source reads nothing for `title`.
    w.notes.borrow_mut().remove(&7);
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_resource"));
    assert_eq!(error_fields(&result), Some(Value::List(vec![s("title")])));
    assert_eq!(result.diff, held.diff);
    assert!(w.runner.calls.borrow().is_empty());
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.status, EntryStatus::NeedsReview);
    assert_eq!(row.result.unwrap().diff, held.diff);
}

#[test]
fn unknown_route_with_base_refused() {
    let w = World::new();
    let mut sent = entry(
        1,
        "ss-admin-api/test-nowhere",
        Value::map([("a", s("b"))]),
        1_000,
    );
    sent.base = Some(speedyspec_admin_journal_contracts::EntryBase {
        resource: "nowhere".into(),
        fields: BTreeMap::from([("a".to_string(), s("a"))]),
    });
    let result = w.apply_one(ALICE, sent);
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_unavailable"));
    let area = result
        .error
        .as_ref()
        .unwrap()
        .get("data")
        .unwrap()
        .get("area");
    assert_eq!(area, Some(&s("route")));
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Refused));
}

#[test]
fn resolve_method_gone_keeps_held() {
    let w = World::new();
    held_conflict(&w, 1);
    // A later release made the route read-only.
    let mut note = w
        .routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == NOTE)
        .unwrap();
    note.methods = vec![RestMethod::Get];
    w.routes.register(note).unwrap();
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_read_only"));
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::NeedsReview));
}

// ---- The wall clock -------------------------------------------------------------------------------------------------

/// An entry late in a long batch is claimed when its turn comes, not when the batch arrived: entry 1 runs for 301 s
/// (past the claim TTL), and a resend arriving while entry 2 runs finds entry 2's claim fresh.
#[test]
fn late_entry_of_long_batch_claimed_at_wall_time() {
    let w = World::new();
    let second = note_entry(2, 7, body("Two", "two\n"), None);
    let inner = Rc::new(RefCell::new(None));
    {
        let (wall, route, replay) = (w.wall.clone(), w.note_route.clone(), w.replay.clone());
        let (resend, inner) = (second.clone(), inner.clone());
        *w.note_route.during.borrow_mut() = Some(Box::new(move || {
            wall.set(RECEIVED + (CLAIM_TTL_SECS + 1) * 1000);
            *route.during.borrow_mut() = Some(Box::new(move || {
                let received = RECEIVED + (CLAIM_TTL_SECS + 2) * 1000;
                *inner.borrow_mut() = Some(replay.apply(ALICE, vec![resend], received));
            }));
        }));
    }
    let results = w.apply(
        ALICE,
        vec![note_entry(1, 7, body("One", "one\n"), None), second],
    );
    assert_eq!(results[0].status, EntryStatus::Applied);
    assert_eq!(results[1].status, EntryStatus::Applied);
    let inner = inner.borrow_mut().take().unwrap().remove(0);
    assert_eq!(inner.status, EntryStatus::Duplicate);
    assert_eq!(
        code(&inner).as_deref(),
        Some("ss_admin_journal_in_progress")
    );
    assert_eq!(w.note_route.runs.borrow().len(), 2, "entry 2 ran once");
    // Records are stamped with the wall clock too.
    let row = w.store.row(&id(2)).unwrap();
    assert_eq!(row.updated_ms, RECEIVED + (CLAIM_TTL_SECS + 1) * 1000);
}

// ---- The journal's own failures -------------------------------------------------------------------------------------

/// A transaction that will not begin: nothing ran, and the entry is held `refused` (retried on resend), not failed.
#[test]
fn begin_failure_holds_entry_refused() {
    let w = World::new();
    w.transaction.fail_begin.set(true);
    let entry = note_entry(1, 7, body("Hi", "x\n"), None);
    let result = w.apply_one(ALICE, entry.clone());
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_store"));
    assert_eq!(error_status(&result), Some(500));
    assert!(w.runner.calls.borrow().is_empty());
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Refused));
    // The cause is logged once, where it became the generic store error.
    let logs = w.logs.borrow().clone();
    assert_eq!(logs.len(), 1, "{logs:?}");
    assert!(logs[0].contains("begin was refused"), "{logs:?}");
    // Retried on resend.
    w.transaction.fail_begin.set(false);
    assert_eq!(w.apply_one(ALICE, entry).status, EntryStatus::Applied);
    assert_eq!(w.note(7).title, "Hi");
}

/// A commit that fails: the route's writes roll back, the cache is flushed, and the entry is held `refused`.
#[test]
fn commit_failure_holds_entry_refused() {
    let w = World::new();
    w.transaction.fail_commit.set(true);
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_store"));
    assert_eq!(w.note(7).title, "Hello");
    assert_eq!(w.flushes.get(), 1);
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Refused));
    assert_eq!(w.transaction.events(), vec!["begin", "commit", "rollback"]);
    assert!(w.logs.borrow()[0].contains("commit was refused"));
}

/// When even the `refused` record fails, the claim stays `Applying` (a resend takes it over after the TTL) and the
/// store's error is answered, held.
#[test]
fn failed_refused_record_leaves_the_claim() {
    let w = World::new();
    w.transaction.fail_begin.set(true);
    w.store.failing_records.set(1);
    let result = w.apply_one(ALICE, note_entry(1, 7, body("Hi", "x\n"), None));
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_store"));
    assert_eq!(status_of(&w, 1), Some(EntryStatus::Applying));
    assert_eq!(w.logs.borrow().len(), 2);
}

/// A store that cannot claim: nothing about the entry is known, and nothing is final.
#[test]
fn claim_failure_answers_held() {
    struct Broken;
    impl speedyspec_admin_journal_contracts::JournalStore for Broken {
        fn claim(
            &self,
            _: &speedyspec_admin_journal_contracts::JournalEntry,
            _: u64,
            _: i64,
            _: i64,
        ) -> Result<
            speedyspec_admin_journal_contracts::Claim,
            speedyspec_admin_journal_contracts::JournalError,
        > {
            Err(speedyspec_admin_journal_contracts::JournalError::Store(
                "gone".into(),
            ))
        }
        fn record(
            &self,
            _: &speedyspec_admin_journal_contracts::EntryId,
            _: EntryStatus,
            _: &speedyspec_admin_journal_contracts::EntryResult,
            _: i64,
        ) -> Result<(), speedyspec_admin_journal_contracts::JournalError> {
            unreachable!()
        }
        fn find(
            &self,
            _: &speedyspec_admin_journal_contracts::EntryId,
        ) -> Result<Option<StoredEntry>, speedyspec_admin_journal_contracts::JournalError> {
            unreachable!()
        }
        fn reclaim(
            &self,
            _: &speedyspec_admin_journal_contracts::EntryId,
            _: u64,
            _: &[EntryStatus],
            _: i64,
        ) -> Result<bool, speedyspec_admin_journal_contracts::JournalError> {
            unreachable!()
        }
        fn held(
            &self,
            _: u64,
            _: &[EntryStatus],
            _: u32,
            _: u32,
        ) -> Result<(Vec<StoredEntry>, u64), speedyspec_admin_journal_contracts::JournalError>
        {
            unreachable!()
        }
        fn purge(
            &self,
            _: i64,
            _: u32,
        ) -> Result<u64, speedyspec_admin_journal_contracts::JournalError> {
            Err(speedyspec_admin_journal_contracts::JournalError::Store(
                "purge gone".into(),
            ))
        }
    }
    let w = World::new();
    let logs = Rc::new(RefCell::new(Vec::new()));
    let kept = logs.clone();
    let replay = speedyspec_admin_journal::Replay::new(speedyspec_admin_journal::ReplayPorts {
        store: Rc::new(Broken),
        transaction: w.transaction.clone(),
        runner: w.runner.clone(),
        routes: w.routes.clone(),
        sources: w.sources.clone(),
        clock: w.clock.clone(),
        wall_clock: Rc::new(|| RECEIVED),
        differ: Rc::new(speedyspec_wp_text_diff::HordeSequenceDiffer),
        after_rollback: Rc::new(|| {}),
        log: Rc::new(move |line: &str| kept.borrow_mut().push(line.to_owned())),
    });
    let result = replay
        .apply(
            ALICE,
            vec![note_entry(1, 7, body("Hi", "x\n"), None)],
            RECEIVED,
        )
        .remove(0);
    assert_eq!(result.status, EntryStatus::Refused);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_store"));
    assert!(w.runner.calls.borrow().is_empty());
    let logs = logs.borrow();
    assert_eq!(
        logs.len(),
        2,
        "the purge's failure and the claim's: {logs:?}"
    );
    assert!(
        logs[0].contains("purge gone") && logs[1].contains("gone"),
        "{logs:?}"
    );
}

/// A resolve whose transaction will not begin stays held for review, its diff kept.
#[test]
fn resolve_begin_failure_keeps_held() {
    let w = World::new();
    let held = held_conflict(&w, 1);
    w.transaction.fail_begin.set(true);
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_store"));
    assert_eq!(result.diff, held.diff);
    assert!(w.runner.calls.borrow().is_empty());
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.status, EntryStatus::NeedsReview);
    assert_eq!(row.result.unwrap().diff, held.diff);
}

/// A resolve whose commit fails: its writes roll back, and it stays held for review.
#[test]
fn resolve_commit_failure_keeps_held() {
    let w = World::new();
    let held = held_conflict(&w, 1);
    w.transaction.fail_commit.set(true);
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_journal_store"));
    assert_eq!(result.diff, held.diff);
    assert_eq!(w.note(7).title, "Other");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::NeedsReview));
}

// ---- A resolve refused ----------------------------------------------------------------------------------------------

/// The route went away (a later release): the resolve is refused for now and the entry stays held, diff kept.
#[test]
fn resolve_route_gone_keeps_held() {
    let w = World::new();
    let held = held_conflict(&w, 1);
    assert!(w.routes.unregister(&route(NOTE)));
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_unavailable"));
    assert_eq!(result.diff, held.diff);
    let row = w.store.row(&id(1)).unwrap();
    assert_eq!(row.status, EntryStatus::NeedsReview);
    assert_eq!(row.result.unwrap().diff, held.diff);
}

/// The route answers unavailable while resolving: rolled back, flushed, and still held for review.
#[test]
fn resolve_route_unavailable_keeps_held() {
    let w = World::new();
    let held = held_conflict(&w, 1);
    w.note_route.mode.set(Mode::Unavailable);
    let values = BTreeMap::from([("title".to_string(), s("Chosen"))]);
    let result = w
        .replay
        .resolve(ALICE, &id(1), Resolution::Values(values))
        .unwrap();
    assert_eq!(result.status, EntryStatus::NeedsReview);
    assert_eq!(code(&result).as_deref(), Some("ss_admin_unavailable"));
    assert_eq!(result.diff, held.diff);
    assert_eq!(w.flushes.get(), 1);
    assert_eq!(w.note(7).title, "Other");
    assert_eq!(status_of(&w, 1), Some(EntryStatus::NeedsReview));
}
