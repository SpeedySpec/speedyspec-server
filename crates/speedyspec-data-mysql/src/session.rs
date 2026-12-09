//! A request's read-only lock over the MySQL sessions one factory opened (P41).

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use speedyspec_data::{DbError, EngineFactory};

use crate::MySqlStore;
use crate::factory::LockedMySqlEngineFactory;

/// Locks the sessions of the engines [`SessionAccess::factory`] builds read-only for the rest of a request: a
/// read-write worker serving a request that may only read. The lock holds for the sessions those stores have now and
/// any they open before their reset; the reset at request end (`SqlStore::reset`, the registry's `reset_all`) lifts
/// it and leaves each session as its engine opens it.
#[derive(Clone, Default)]
pub struct SessionAccess {
    stores: Rc<RefCell<Vec<Weak<MySqlStore>>>>,
    locked: Rc<Cell<bool>>,
}

impl SessionAccess {
    pub fn new() -> Self {
        Self::default()
    }

    /// A MySQL engine factory (as [`crate::MySqlEngineFactory`]) whose stores this lock covers.
    pub fn factory(&self) -> Rc<dyn EngineFactory> {
        Rc::new(LockedMySqlEngineFactory(self.clone()))
    }

    /// Locks every session read-only now, for the rest of the request: `SET SESSION TRANSACTION READ ONLY`, read back.
    ///
    /// # Errors
    ///
    /// The first store whose session could not be locked; that session is dropped, so nothing is served on it.
    pub fn read_only(&self) -> Result<(), DbError> {
        self.locked.set(true);
        let stores: Vec<Rc<MySqlStore>> = self
            .stores
            .borrow()
            .iter()
            .filter_map(Weak::upgrade)
            .collect();
        let mut first = None;
        for store in stores {
            if let Err(e) = store.lock_read_only() {
                first.get_or_insert(e);
            }
        }
        first.map_or(Ok(()), Err)
    }

    /// The lock a store shares.
    pub(crate) fn lock(&self) -> Rc<Cell<bool>> {
        self.locked.clone()
    }

    /// Covers `store`.
    pub(crate) fn track(&self, store: &Rc<MySqlStore>) {
        let mut stores = self.stores.borrow_mut();
        stores.retain(|s| s.strong_count() > 0);
        stores.push(Rc::downgrade(store));
    }
}
