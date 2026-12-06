//! The Repository: [`JournalStore`] over the journal table.

use std::rc::Rc;

use speedyspec_admin_journal_contracts::{
    CLAIM_TTL_SECS, Claim, EntryId, EntryResult, EntryStatus, JournalEntry, JournalError,
    JournalStore, StoredEntry,
};
use speedyspec_data::DbError;
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpValue, Wpdb};

use crate::mapper::{COLUMNS, EntryMapper};
use crate::schema::{create_table_sql, journal_table, prepare};

/// The statuses a row is purged in once its last update is older than retention: the finished ones; `refused`, held
/// only until a resend retries it (one never resent is abandoned); and `applying`, a claim whose request died long
/// ago. `needs-review` stays until the user resolves or discards it.
const PURGED: [EntryStatus; 6] = [
    EntryStatus::Applied,
    EntryStatus::Merged,
    EntryStatus::Failed,
    EntryStatus::Discarded,
    EntryStatus::Refused,
    EntryStatus::Applying,
];

/// [`JournalStore`] over `{prefix}speedyspec_admin_journal`.
pub struct SqlJournalStore {
    wpdb: Rc<dyn Wpdb>,
}

fn text(value: &str) -> WpValue {
    WpValue::Str(value.to_owned())
}

fn int(value: i64) -> WpValue {
    WpValue::Int(value)
}

fn uid(user: u64) -> Result<WpValue, JournalError> {
    i64::try_from(user)
        .map(WpValue::Int)
        .map_err(|_| JournalError::Store("the user id is too large".into()))
}

fn status_args(statuses: &[EntryStatus]) -> Vec<WpValue> {
    statuses
        .iter()
        .map(|s| text(EntryMapper::status_column(*s)))
        .collect()
}

/// `%s, %s, ...`, one per item.
fn placeholders(count: usize) -> String {
    vec!["%s"; count].join(", ")
}

impl SqlJournalStore {
    /// A store over `wpdb`.
    pub fn new(wpdb: Rc<dyn Wpdb>) -> Self {
        Self { wpdb }
    }

    fn table(&self) -> Result<String, JournalError> {
        journal_table(&*self.wpdb)
    }

    /// Runs `template` with `args`.
    fn exec(&self, template: &str, args: &[WpValue]) -> Result<QueryOutcome, JournalError> {
        self.exec_in(template, args, true)
    }

    /// [`exec`](Self::exec), with `create` saying whether a missing table may be created.
    fn exec_in(
        &self,
        template: &str,
        args: &[WpValue],
        create: bool,
    ) -> Result<QueryOutcome, JournalError> {
        let sql = prepare(&*self.wpdb, template, args)?;
        self.send(&sql, create)
            .map_err(|e| JournalError::Store(e.to_string()))
    }

    /// Sends `sql`; when the journal table of the current blog does not exist yet, creates it and sends it once more.
    ///
    /// The table is created on first use so a subsite, or a site made after the release switch, needs no migration
    /// (`migrate` covers the main site and writes the version option; this never does). The failure is matched
    /// narrowly: both engines report a missing table as `DbError::Engine` with code `1146` (MySQL's
    /// ER_NO_SUCH_TABLE, which the SQLite engine reports in MySQL's words), and the message must name the journal
    /// table. Any other error, and a second failure, is returned as it is. Never inside an open transaction on MySQL
    /// (`CREATE TABLE` commits it): claims run before the entry's transaction begins, and statements that run inside
    /// it pass `create = false`, for which a missing table is an error like any other.
    ///
    /// The first attempt runs with errors suppressed, so a table that is about to be created logs no database error.
    fn send(&self, sql: &[u8], create: bool) -> Result<QueryOutcome, WpDbError> {
        if !create {
            return self.wpdb.query_bytes(sql);
        }
        let quiet = self.wpdb.suppress_errors(true);
        let first = self.wpdb.query_bytes(sql);
        self.wpdb.suppress_errors(quiet);
        let Err(WpDbError::Db(DbError::Engine {
            code: Some(code),
            message,
            ..
        })) = &first
        else {
            return first;
        };
        let Ok(table) = self.table() else {
            return first;
        };
        if code != "1146" || !message.contains(&table) {
            return first;
        }
        self.wpdb.query_bytes(create_table_sql(&table).as_bytes())?;
        self.wpdb.query_bytes(sql)
    }

    /// Runs a write and returns the rows it changed.
    fn changed(&self, template: &str, args: &[WpValue]) -> Result<u64, JournalError> {
        Ok(match self.exec(template, args)? {
            QueryOutcome::Affected { rows, .. } => rows,
            _ => 0,
        })
    }

    fn rows(
        &self,
        template: &str,
        args: &[WpValue],
    ) -> Result<Vec<speedyspec_wp_db_contracts::WpRow>, JournalError> {
        self.rows_in(template, args, true)
    }

    fn rows_in(
        &self,
        template: &str,
        args: &[WpValue],
        create: bool,
    ) -> Result<Vec<speedyspec_wp_db_contracts::WpRow>, JournalError> {
        Ok(match self.exec_in(template, args, create)? {
            QueryOutcome::Rows(rows) => rows.as_ref().clone(),
            _ => Vec::new(),
        })
    }

    fn find_in(&self, id: &EntryId, create: bool) -> Result<Option<StoredEntry>, JournalError> {
        let template = format!("SELECT {COLUMNS} FROM {} WHERE id = %s", self.table()?);
        let rows = self.rows_in(&template, &[text(id.as_str())], create)?;
        rows.first().map(EntryMapper::stored).transpose()
    }

    /// The insert that claims `entry`: `Ok(None)` when it went in, `Ok(Some(message))` when a constraint refused it
    /// (in practice the id exists), with the database's own message.
    fn insert(
        &self,
        entry: &JournalEntry,
        user: u64,
        as_of_ms: i64,
        now_ms: i64,
    ) -> Result<Option<String>, JournalError> {
        let template = format!(
            "INSERT INTO {} (id, user_id, route, method, entry, as_of, status, result, received_at, updated_at) \
             VALUES (%s, %d, %s, %s, %s, %d, %s, NULL, %d, %d)",
            self.table()?
        );
        let args = [
            text(entry.id.as_str()),
            uid(user)?,
            text(entry.route.as_str()),
            text(EntryMapper::method_column(entry)),
            text(&EntryMapper::entry_text(entry)?),
            int(as_of_ms),
            text(EntryMapper::status_column(EntryStatus::Applying)),
            int(now_ms),
            int(now_ms),
        ];
        let sql = prepare(&*self.wpdb, &template, &args)?;
        // The duplicate key is an answer here, not a failure to print.
        let quiet = self.wpdb.suppress_errors(true);
        let outcome = self.send(&sql, true);
        self.wpdb.suppress_errors(quiet);
        match outcome {
            Ok(_) => Ok(None),
            Err(e @ WpDbError::Db(DbError::Constraint { .. })) => Ok(Some(e.to_string())),
            Err(e) => Err(JournalError::Store(e.to_string())),
        }
    }
}

impl JournalStore for SqlJournalStore {
    fn claim(
        &self,
        entry: &JournalEntry,
        user: u64,
        as_of_ms: i64,
        now_ms: i64,
    ) -> Result<Claim, JournalError> {
        // A row purged between the failed insert and the read is gone: insert again.
        let mut refused = String::new();
        for _ in 0..2 {
            match self.insert(entry, user, as_of_ms, now_ms)? {
                None => return Ok(Claim::Claimed),
                Some(why) => refused = why,
            }
            let Some(existing) = self.find(&entry.id)? else {
                continue;
            };
            let stale_before = now_ms.saturating_sub(CLAIM_TTL_SECS.saturating_mul(1000));
            if existing.status != EntryStatus::Applying
                || existing.user != user
                || existing.updated_ms >= stale_before
            {
                return Ok(Claim::Existing(existing));
            }
            // A stale claim of the same user: one conditional update decides who takes it over.
            let template = format!(
                "UPDATE {} SET route = %s, method = %s, entry = %s, as_of = %d, updated_at = %d \
                 WHERE id = %s AND user_id = %d AND status = %s AND updated_at < %d",
                self.table()?
            );
            let args = [
                text(entry.route.as_str()),
                text(EntryMapper::method_column(entry)),
                text(&EntryMapper::entry_text(entry)?),
                int(as_of_ms),
                int(now_ms),
                text(entry.id.as_str()),
                uid(user)?,
                text(EntryMapper::status_column(EntryStatus::Applying)),
                int(stale_before),
            ];
            if self.changed(&template, &args)? == 1 {
                return Ok(Claim::Claimed);
            }
            return match self.find(&entry.id)? {
                Some(current) => Ok(Claim::Existing(current)),
                None => continue,
            };
        }
        // Not a duplicate after all, or one that kept vanishing: say what the database said.
        Err(JournalError::Store(format!(
            "the journal row could not be claimed: {refused}"
        )))
    }

    fn record(
        &self,
        id: &EntryId,
        status: EntryStatus,
        result: &EntryResult,
        now_ms: i64,
    ) -> Result<(), JournalError> {
        let template = format!(
            "UPDATE {} SET status = %s, result = %s, updated_at = %d WHERE id = %s",
            self.table()?
        );
        let args = [
            text(EntryMapper::status_column(status)),
            text(&EntryMapper::result_text(result)?),
            int(now_ms),
            text(id.as_str()),
        ];
        // `record` runs between the entry transaction's begin and commit, so it never creates the table: on MySQL a
        // `CREATE TABLE` would implicitly commit the route's writes. A missing table is an error here (the claim made
        // the table before the transaction began).
        let changed = match self.exec_in(&template, &args, false)? {
            QueryOutcome::Affected { rows, .. } => rows,
            _ => 0,
        };
        // An engine that counts changed rather than matched rows says 0 for an unchanged row: look the row up.
        if changed == 0 && self.find_in(id, false)?.is_none() {
            return Err(JournalError::Store(format!(
                "the journal row {} does not exist",
                id.as_str()
            )));
        }
        Ok(())
    }

    fn find(&self, id: &EntryId) -> Result<Option<StoredEntry>, JournalError> {
        self.find_in(id, true)
    }

    fn reclaim(
        &self,
        id: &EntryId,
        user: u64,
        from: &[EntryStatus],
        now_ms: i64,
    ) -> Result<bool, JournalError> {
        if from.is_empty() {
            return Ok(false);
        }
        let template = format!(
            "UPDATE {} SET status = %s, updated_at = %d WHERE id = %s AND user_id = %d AND status IN ({})",
            self.table()?,
            placeholders(from.len())
        );
        let mut args = vec![
            text(EntryMapper::status_column(EntryStatus::Applying)),
            int(now_ms),
            text(id.as_str()),
            uid(user)?,
        ];
        args.extend(status_args(from));
        Ok(self.changed(&template, &args)? == 1)
    }

    fn held(
        &self,
        user: u64,
        statuses: &[EntryStatus],
        page: u32,
        per_page: u32,
    ) -> Result<(Vec<StoredEntry>, u64), JournalError> {
        if statuses.is_empty() {
            return Ok((Vec::new(), 0));
        }
        let per_page = per_page.max(1);
        // u64: `(page - 1) * per_page` must not wrap in 32 bits.
        let offset = u64::from(page.max(1) - 1) * u64::from(per_page);
        // Past `i64::MAX` no row can be: the clamp still answers with the total and an empty page.
        let offset = i64::try_from(offset).unwrap_or(i64::MAX);
        let filter = format!(
            "user_id = %d AND status IN ({})",
            placeholders(statuses.len())
        );
        let mut args = vec![uid(user)?];
        args.extend(status_args(statuses));

        let total = self
            .rows(
                &format!(
                    "SELECT COUNT(*) AS total FROM {} WHERE {filter}",
                    self.table()?
                ),
                &args,
            )?
            .first()
            .and_then(|row| row.get("total"))
            .and_then(|value| value.as_deref())
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.trim().parse::<u64>().ok())
            .ok_or_else(|| JournalError::Store("the journal count is not a number".into()))?;

        args.push(int(i64::from(per_page)));
        args.push(int(offset));
        let rows = self.rows(
            &format!(
                "SELECT {COLUMNS} FROM {} WHERE {filter} ORDER BY as_of ASC, id ASC LIMIT %d OFFSET %d",
                self.table()?
            ),
            &args,
        )?;
        let entries = rows
            .iter()
            .map(EntryMapper::stored)
            .collect::<Result<Vec<_>, _>>()?;
        Ok((entries, total))
    }

    fn purge(&self, older_than_ms: i64, limit: u32) -> Result<u64, JournalError> {
        if limit == 0 {
            return Ok(0);
        }
        // Pick the oldest ids, then delete exactly those that are still purgeable and old: portable where
        // `DELETE ... LIMIT` is not, and a row that changed in between is left alone.
        let filter = format!(
            "status IN ({}) AND updated_at < %d",
            placeholders(PURGED.len())
        );
        let mut args = status_args(&PURGED);
        args.push(int(older_than_ms));
        let mut pick = args.clone();
        pick.push(int(i64::from(limit)));
        let ids: Vec<WpValue> = self
            .rows(
                &format!(
                    "SELECT id FROM {} WHERE {filter} ORDER BY updated_at ASC, id ASC LIMIT %d",
                    self.table()?
                ),
                &pick,
            )?
            .iter()
            .filter_map(|row| row.get("id").cloned().flatten())
            .filter_map(|bytes| String::from_utf8(bytes).ok())
            .map(WpValue::Str)
            .collect();
        if ids.is_empty() {
            return Ok(0);
        }
        let mut delete_args = ids.clone();
        delete_args.extend(args);
        self.changed(
            &format!(
                "DELETE FROM {} WHERE id IN ({}) AND {filter}",
                self.table()?,
                placeholders(ids.len())
            ),
            &delete_args,
        )
    }
}
