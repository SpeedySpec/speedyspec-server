//! Skew correction and the clock a replay runs under.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use speedyspec_admin_journal_contracts::AdminClock;

/// The wall clock a replay stamps claims and records with: milliseconds since the Unix epoch, read at each call.
pub type WallClock = Rc<dyn Fn() -> i64>;

/// The operating system's time in milliseconds since the Unix epoch (negative before it).
pub fn system_ms() -> i64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_millis()).unwrap_or(i64::MAX),
        Err(before) => -i64::try_from(before.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

/// The server time an offline entry was made, corrected for the client's clock skew.
///
/// The skew is `received_ms - client_now_ms`: how far the client's clock was from the server's when the batch
/// arrived. It is added to `created_at_ms`, then the result is clamped to `received_ms`, since an entry cannot
/// have been made in the future. There is no lower clamp; replay checks retention.
pub fn as_of_ms(created_at_ms: i64, client_now_ms: i64, received_ms: i64) -> i64 {
    created_at_ms
        .saturating_add(received_ms.saturating_sub(client_now_ms))
        .min(received_ms)
}

/// Strategy: the system clock, overridden by the as-of time while an entry is replayed.
///
/// One instance is shared (an `Rc`) by the replay and the container's `AdminClock`, so routes read the as-of
/// time of the entry being replayed.
pub struct AsOfClock {
    system: Rc<dyn Fn() -> i64>,
    as_of: Cell<Option<i64>>,
}

impl AsOfClock {
    /// A clock over `system`, which returns the current time in milliseconds.
    pub fn new(system: Rc<dyn Fn() -> i64>) -> Self {
        Self {
            system,
            as_of: Cell::new(None),
        }
    }

    /// A clock over the operating system's time.
    pub fn system() -> Self {
        Self::new(Rc::new(system_ms))
    }

    /// Makes `as_of_ms` the time until the returned guard drops, when the previous value is restored.
    pub fn scope(&self, as_of_ms: i64) -> AsOfGuard<'_> {
        let previous = self.as_of.replace(Some(as_of_ms));
        AsOfGuard {
            clock: self,
            previous,
        }
    }
}

impl AdminClock for AsOfClock {
    fn now_ms(&self) -> i64 {
        self.as_of.get().unwrap_or_else(|| (self.system)())
    }

    fn as_of_ms(&self) -> Option<i64> {
        self.as_of.get()
    }
}

/// Memento: holds the as-of value from before [`AsOfClock::scope`] and restores it on drop, also on unwind.
#[must_use = "the as-of time ends when the guard drops"]
pub struct AsOfGuard<'a> {
    clock: &'a AsOfClock,
    previous: Option<i64>,
}

impl Drop for AsOfGuard<'_> {
    fn drop(&mut self) {
        self.clock.as_of.set(self.previous);
    }
}
