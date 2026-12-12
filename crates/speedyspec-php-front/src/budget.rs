//! The front-wide budget of held request bodies (P50) and token members' answers.
//!
//! A member request's body is held whole before the hub admits it, so before anyone is signed in: one front serves
//! the whole hub, and slow concurrent uploads must not exhaust its memory. A token member's answer is held whole too
//! (the hub's admit answer carries it, up to 64 MiB), from the same budget. Every held byte is reserved from one
//! [`BodyBudget`] first; a [`Reservation`] gives its bytes back when it is dropped, whichever way the request ends
//! (answered, failed, timed out, or abandoned by its client).
//!
//! Patterns: a counting semaphore of bytes, with RAII release (the reservation is the permit).

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The bytes the front may hold across all requests at once.
#[derive(Debug)]
pub(crate) struct BodyBudget {
    limit: usize,
    used: AtomicUsize,
}

impl BodyBudget {
    pub(crate) fn new(limit: usize) -> Arc<BodyBudget> {
        Arc::new(BodyBudget {
            limit,
            used: AtomicUsize::new(0),
        })
    }

    /// Reserves `bytes`, or `None` when that would take the front past its limit.
    pub(crate) fn reserve(self: &Arc<Self>, bytes: usize) -> Option<Reservation> {
        self.take(bytes).then(|| Reservation {
            budget: self.clone(),
            bytes,
        })
    }

    /// The bytes reserved now.
    #[cfg(test)]
    pub(crate) fn used(&self) -> usize {
        self.used.load(Ordering::Acquire)
    }

    fn take(&self, bytes: usize) -> bool {
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(bytes).filter(|total| *total <= self.limit)
            })
            .is_ok()
    }

    fn give_back(&self, bytes: usize) {
        self.used.fetch_sub(bytes, Ordering::AcqRel);
    }
}

/// Bytes reserved from a [`BodyBudget`] for one request's body, given back when dropped.
#[derive(Debug)]
pub(crate) struct Reservation {
    budget: Arc<BodyBudget>,
    bytes: usize,
}

impl Reservation {
    /// Makes the reservation at least `bytes`; `false` (and unchanged) when that would take the front past its limit.
    pub(crate) fn grow_to(&mut self, bytes: usize) -> bool {
        if bytes <= self.bytes {
            return true;
        }
        if !self.budget.take(bytes - self.bytes) {
            return false;
        }
        self.bytes = bytes;
        true
    }

    /// Takes over `other`'s bytes (of the same budget): both are given back when this one is dropped.
    pub(crate) fn absorb(&mut self, mut other: Reservation) {
        debug_assert!(Arc::ptr_eq(&self.budget, &other.budget));
        self.bytes += other.bytes;
        other.bytes = 0;
    }

    /// Gives back what is reserved beyond `bytes`.
    pub(crate) fn shrink_to(&mut self, bytes: usize) {
        if bytes < self.bytes {
            self.budget.give_back(self.bytes - bytes);
            self.bytes = bytes;
        }
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.budget.give_back(self.bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reservations_share_the_limit_and_give_back_when_dropped() {
        let budget = BodyBudget::new(100);
        let mut one = budget.reserve(60).unwrap();
        assert!(budget.reserve(41).is_none());
        let two = budget.reserve(40).unwrap();
        assert_eq!(budget.used(), 100);
        assert!(!one.grow_to(61));
        drop(two);
        assert!(one.grow_to(90));
        assert!(one.grow_to(10), "a smaller size is already held");
        assert_eq!(budget.used(), 90);
        one.shrink_to(30);
        assert_eq!(budget.used(), 30);
        drop(one);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn an_absorbed_reservation_is_given_back_with_the_one_that_took_it() {
        let budget = BodyBudget::new(100);
        let mut body = budget.reserve(10).unwrap();
        let answer = budget.reserve(50).unwrap();
        body.absorb(answer);
        assert_eq!(budget.used(), 60);
        drop(body);
        assert_eq!(budget.used(), 0);
    }

    #[test]
    fn a_reservation_past_the_limit_or_overflowing_is_refused() {
        let budget = BodyBudget::new(10);
        assert!(budget.reserve(11).is_none());
        let mut held = budget.reserve(0).unwrap();
        assert!(!held.grow_to(usize::MAX));
        assert_eq!(budget.used(), 0);
    }
}
