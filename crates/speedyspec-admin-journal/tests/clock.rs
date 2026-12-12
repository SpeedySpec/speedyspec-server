//! Skew correction and the as-of clock.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;

use speedyspec_admin_journal::{AsOfClock, as_of_ms};
use speedyspec_admin_journal_contracts::AdminClock;

fn fixed(ms: i64) -> AsOfClock {
    AsOfClock::new(Rc::new(move || ms))
}

#[test]
fn client_behind_server() {
    // The client clock is 60 s slow: the entry was made 60 s later than it says.
    assert_eq!(as_of_ms(1_000_000, 1_040_000, 1_100_000), 1_060_000);
}

#[test]
fn client_ahead_server() {
    assert_eq!(as_of_ms(1_000_000, 1_060_000, 1_100_000), 1_040_000);
}

#[test]
fn future_clamped_to_receipt() {
    assert_eq!(as_of_ms(5_000_000, 0, 1_000), 1_000);
}

#[test]
fn scope_overrides_now() {
    let clock = fixed(9_000);
    assert_eq!(clock.as_of_ms(), None);
    assert_eq!(clock.now_ms(), 9_000);
    let _guard = clock.scope(4_500);
    assert_eq!(clock.now_ms(), 4_500);
    assert_eq!(clock.as_of_ms(), Some(4_500));
}

#[test]
fn scope_restores_on_drop() {
    let clock = fixed(9_000);
    {
        let _guard = clock.scope(4_500);
    }
    assert_eq!(clock.as_of_ms(), None);
    assert_eq!(clock.now_ms(), 9_000);
}

#[test]
fn nested_scopes_restore() {
    let clock = fixed(9_000);
    let outer = clock.scope(1_000);
    {
        let _inner = clock.scope(2_000);
        assert_eq!(clock.as_of_ms(), Some(2_000));
    }
    assert_eq!(clock.as_of_ms(), Some(1_000));
    drop(outer);
    assert_eq!(clock.as_of_ms(), None);
}

#[test]
fn scope_restores_on_panic() {
    let clock = fixed(9_000);
    let result = catch_unwind(AssertUnwindSafe(|| {
        let _guard = clock.scope(4_500);
        panic!("route panicked");
    }));
    assert!(result.is_err());
    assert_eq!(clock.as_of_ms(), None);
}

#[test]
fn now_seconds_floor() {
    let clock = fixed(-1);
    assert_eq!(clock.now(), -1);
    let _guard = clock.scope(1_999);
    assert_eq!(clock.now(), 1);
}

#[test]
fn system_clock_is_recent() {
    assert!(AsOfClock::system().now_ms() > 1_700_000_000_000);
}
