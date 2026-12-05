//! What the three Repositories share: table names, prepared statements, row access, the Unit of Work, and the
//! per-engine Strategy for raising the blogs sequence.

use speedyspec_admin_members_contracts::MembersError;
use speedyspec_data::DbError;
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpRow, WpValue, Wpdb};

/// The fixed description of any store failure.
pub(crate) const STORAGE: &str = "the member store failed";
/// The fixed description of a failure to take the allocation lock.
pub(crate) const LOCK_FAILED: &str = "the member allocation lock could not be taken";
/// The fixed description of a stored row that does not read back.
pub(crate) const UNREADABLE: &str = "a stored row could not be read";

/// How the hub raises the `{base}blogs` auto-increment above a member's id, so a blog created later never takes it.
///
/// `Wpdb` exposes no engine, so whoever builds the registry says which engine it runs on. `None` raises nothing: a
/// single-site hub, or an engine whose blogs table has no sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlogSequence {
    /// `ALTER TABLE {base}blogs AUTO_INCREMENT = n`.
    MySql,
    /// An upsert of `sqlite_sequence` for `{base}blogs`; meaningful only when that table is `AUTOINCREMENT`.
    Sqlite,
    /// Raises nothing.
    None,
}

/// The database lock that serializes id allocation across replicas.
const ADD_LOCK: &str = "speedyspec_members_add";

impl BlogSequence {
    /// Takes the cross-replica allocation lock (MySQL's `GET_LOCK`); the other strategies need none beyond their
    /// transaction. Every exit path must call [`unlock`](Self::unlock).
    pub(crate) fn lock(self, db: &dyn Wpdb) -> Result<(), MembersError> {
        if self != Self::MySql {
            return Ok(());
        }
        let got = scalar(
            db,
            "SELECT COALESCE(GET_LOCK(%s, 10), 0) AS n",
            &[text(ADD_LOCK)],
        )?;
        if got == 1 {
            Ok(())
        } else {
            Err(MembersError::Storage(LOCK_FAILED))
        }
    }

    /// Releases the allocation lock; a failure to release is not worth masking the operation's own result.
    pub(crate) fn unlock(self, db: &dyn Wpdb) {
        if self == Self::MySql {
            let _ = run(db, "SELECT RELEASE_LOCK(%s) AS n", &[text(ADD_LOCK)]);
        }
    }

    /// The id the next blog would get: MySQL's `AUTO_INCREMENT`, SQLite's `sqlite_sequence.seq + 1`. Deleted
    /// blogs' ids stay counted here, so they are never reused.
    pub(crate) fn next_blog_id(self, db: &dyn Wpdb) -> Result<u64, MembersError> {
        let blogs = table(db, "blogs");
        match self {
            Self::None => Ok(1),
            Self::MySql => {
                // MySQL 8 serves information_schema.TABLES.AUTO_INCREMENT from a cache (24h by default). A stale
                // value is lower than the true counter, which would let a deleted blog's id be reused, so ask for
                // fresh statistics first. MySQL 5.7 and MariaDB lack the variable: the error is ignored.
                let _ = run(db, "SET SESSION information_schema_stats_expiry = 0", &[]);
                scalar(
                    db,
                    "SELECT COALESCE(MAX(AUTO_INCREMENT), 1) AS n FROM information_schema.TABLES \
                 WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME = %s",
                    &[WpValue::Str(blogs)],
                )
            }
            Self::Sqlite => scalar(
                db,
                "SELECT COALESCE(MAX(seq), 0) + 1 AS n FROM sqlite_sequence WHERE name = %s",
                &[WpValue::Str(blogs)],
            ),
        }
    }

    /// The table options WordPress's `get_charset_collate()` appends on MySQL; nothing elsewhere. `Wpdb` exposes
    /// the charset only, so the collation is the server's default for it.
    pub(crate) fn table_options(self, db: &dyn Wpdb) -> String {
        let charset = db.charset();
        let plain = !charset.is_empty()
            && charset
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if self == Self::MySql && plain {
            format!(" DEFAULT CHARACTER SET {charset}")
        } else {
            String::new()
        }
    }

    /// Makes `{base}blogs` hand out ids above `last`.
    pub(crate) fn raise_above(self, db: &dyn Wpdb, last: u64) -> Result<(), MembersError> {
        let blogs = table(db, "blogs");
        match self {
            Self::None => Ok(()),
            Self::MySql => {
                let next = int(last.saturating_add(1))?;
                run(
                    db,
                    &format!("ALTER TABLE {blogs} AUTO_INCREMENT = %d"),
                    &[next],
                )
                .map(drop)
            }
            Self::Sqlite => {
                let name = WpValue::Str(blogs);
                let last = int(last)?;
                run(
                    db,
                    "UPDATE sqlite_sequence SET seq = %d WHERE name = %s AND seq < %d",
                    &[last.clone(), name.clone(), last.clone()],
                )?;
                run(
                    db,
                    "INSERT INTO sqlite_sequence (name, seq) SELECT %s, %d \
                     WHERE NOT EXISTS (SELECT 1 FROM sqlite_sequence WHERE name = %s)",
                    &[name.clone(), last, name],
                )
                .map(drop)
            }
        }
    }
}

/// The hub's base prefix. `blogs` is network-wide with no custom-name override (unlike `users`, which
/// `CUSTOM_USER_TABLE` renames), so its name is always `{base}blogs`.
fn base_prefix(db: &dyn Wpdb) -> String {
    let blogs = db.table_name("blogs");
    blogs.strip_suffix("blogs").unwrap_or(&blogs).to_string()
}

/// `{base}{logical}`.
pub(crate) fn table(db: &dyn Wpdb, logical: &str) -> String {
    format!("{}{logical}", base_prefix(db))
}

/// An id or count as a statement argument.
pub(crate) fn int(n: u64) -> Result<WpValue, MembersError> {
    i64::try_from(n)
        .map(WpValue::Int)
        .map_err(|_| MembersError::Storage(STORAGE))
}

/// Text as a statement argument.
pub(crate) fn text(s: &str) -> WpValue {
    WpValue::Str(s.to_string())
}

/// Prepares `template` with `args` and runs it. A constraint violation is a `Conflict`; any other failure is a
/// `Storage` error with a fixed description.
pub(crate) fn run(
    db: &dyn Wpdb,
    template: &str,
    args: &[WpValue],
) -> Result<QueryOutcome, MembersError> {
    let sql = if args.is_empty() {
        template.as_bytes().to_vec()
    } else {
        db.prepare(Some(template.as_bytes()), args)
            .ok_or(MembersError::Storage(STORAGE))?
    };
    db.query_bytes(&sql).map_err(|e| match e {
        WpDbError::Db(DbError::Constraint { .. }) => MembersError::Conflict,
        _ => MembersError::Storage(STORAGE),
    })
}

/// The rows a `SELECT` returned.
pub(crate) fn rows(
    db: &dyn Wpdb,
    template: &str,
    args: &[WpValue],
) -> Result<Vec<WpRow>, MembersError> {
    match run(db, template, args)? {
        QueryOutcome::Rows(rows) => Ok(rows.as_ref().clone()),
        _ => Ok(Vec::new()),
    }
}

/// The rows a write changed.
pub(crate) fn affected(
    db: &dyn Wpdb,
    template: &str,
    args: &[WpValue],
) -> Result<u64, MembersError> {
    match run(db, template, args)? {
        QueryOutcome::Affected { rows, .. } => Ok(rows),
        _ => Ok(0),
    }
}

/// A column's text; `None` for SQL `NULL` or a missing column.
pub(crate) fn column(row: &WpRow, name: &str) -> Option<String> {
    row.get(name)
        .and_then(Option::as_ref)
        .map(|b| String::from_utf8_lossy(b).into_owned())
}

/// A column that must be an unsigned integer.
pub(crate) fn column_u64(row: &WpRow, name: &str) -> Result<u64, MembersError> {
    column(row, name)
        .and_then(|s| s.parse().ok())
        .ok_or(MembersError::Storage(UNREADABLE))
}

/// A one-value `SELECT ... AS n`.
pub(crate) fn scalar(db: &dyn Wpdb, template: &str, args: &[WpValue]) -> Result<u64, MembersError> {
    let rows = rows(db, template, args)?;
    let row = rows.first().ok_or(MembersError::Storage(UNREADABLE))?;
    column_u64(row, "n")
}

/// The Unit of Work: `BEGIN`, the work, then `COMMIT`; any error rolls everything back.
pub(crate) fn unit_of_work<T>(
    db: &dyn Wpdb,
    work: impl FnOnce() -> Result<T, MembersError>,
) -> Result<T, MembersError> {
    run(db, "BEGIN", &[])?;
    match work() {
        Ok(value) => match run(db, "COMMIT", &[]) {
            Ok(_) => Ok(value),
            Err(e) => {
                let _ = run(db, "ROLLBACK", &[]);
                Err(e)
            }
        },
        Err(e) => {
            let _ = run(db, "ROLLBACK", &[]);
            Err(e)
        }
    }
}

/// `%s` for a value and the argument that goes with it, or a literal `NULL` and no argument.
pub(crate) fn nullable(value: Option<&str>, args: &mut Vec<WpValue>) -> &'static str {
    match value {
        Some(v) => {
            args.push(text(v));
            "%s"
        }
        None => "NULL",
    }
}

/// Now, as a `DATETIME` in UTC.
pub(crate) fn now() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let (days, rest) = ((secs / 86_400) as i64, secs % 86_400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    )
}
