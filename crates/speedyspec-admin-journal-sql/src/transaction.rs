//! The Unit of Work: one entry's route run and its record commit or roll back together.

use std::rc::Rc;

use speedyspec_admin_journal_contracts::{EntryTransaction, JournalError};
use speedyspec_wp_db_contracts::Wpdb;

use crate::schema::run;

/// [`EntryTransaction`] over `START TRANSACTION`, `COMMIT` and `ROLLBACK`.
pub struct SqlEntryTransaction {
    wpdb: Rc<dyn Wpdb>,
}

impl SqlEntryTransaction {
    /// A transaction over `wpdb`'s connection.
    pub fn new(wpdb: Rc<dyn Wpdb>) -> Self {
        Self { wpdb }
    }
}

impl EntryTransaction for SqlEntryTransaction {
    fn begin(&self) -> Result<(), JournalError> {
        run(&*self.wpdb, b"START TRANSACTION").map(|_| ())
    }

    fn commit(&self) -> Result<(), JournalError> {
        run(&*self.wpdb, b"COMMIT").map(|_| ())
    }

    fn rollback(&self) {
        // Rolling back never fails: a connection already gone has nothing left to undo.
        let _ = self.wpdb.query_bytes(b"ROLLBACK");
    }
}
