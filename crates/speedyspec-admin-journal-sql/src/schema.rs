//! The journal table and its migration.

use std::rc::Rc;

use speedyspec_admin_journal_contracts::JournalError;
use speedyspec_wp_db_contracts::{QueryOutcome, WpValue, Wpdb};

/// The journal table's logical name; the blog prefix goes in front of it (`Wpdb::table_name`).
pub const TABLE: &str = "speedyspec_admin_journal";
/// The schema this crate creates.
pub const SCHEMA_VERSION: u32 = 1;
/// The option that records the schema version.
pub const VERSION_OPTION: &str = "speedyspec_admin_journal_db_version";

/// The statement that creates the journal table `table` (already prefixed).
pub fn create_table_sql(table: &str) -> String {
    format!(
        "CREATE TABLE IF NOT EXISTS {table} (id char(36) NOT NULL, user_id bigint(20) unsigned NOT NULL, \
         route varchar(191) NOT NULL, method varchar(10) NOT NULL, entry longtext NOT NULL, \
         as_of bigint(20) NOT NULL, status varchar(20) NOT NULL, result longtext NULL, \
         received_at bigint(20) NOT NULL, updated_at bigint(20) NOT NULL, PRIMARY KEY (id), \
         KEY user_status (user_id, status, as_of), KEY status_updated (status, updated_at)) \
         DEFAULT CHARSET=utf8mb4 COLLATE=utf8mb4_unicode_520_ci"
    )
}

/// Creates and upgrades the journal table.
pub struct JournalSchema {
    wpdb: Rc<dyn Wpdb>,
}

impl JournalSchema {
    /// A schema over `wpdb`.
    pub fn new(wpdb: Rc<dyn Wpdb>) -> Self {
        Self { wpdb }
    }

    /// Creates the table when the stored version is below [`SCHEMA_VERSION`] and records the new version; returns
    /// whether it changed anything.
    ///
    /// Safe to run concurrently: the table is made with `CREATE TABLE IF NOT EXISTS` and the version is written after
    /// it, so two runs leave one table and one version. Both may answer `true` when they race.
    pub fn migrate(&self) -> Result<bool, JournalError> {
        if self.stored_version()? >= SCHEMA_VERSION {
            return Ok(false);
        }
        let table = journal_table(&*self.wpdb)?;
        run(&*self.wpdb, create_table_sql(&table).as_bytes())?;
        let options = self.wpdb.table_name("options");
        let template = format!(
            "INSERT INTO {options} (option_name, option_value, autoload) VALUES (%s, %s, %s) \
             ON DUPLICATE KEY UPDATE option_value = VALUES(option_value)"
        );
        let sql = prepare(
            &*self.wpdb,
            &template,
            &[
                WpValue::Str(VERSION_OPTION.into()),
                WpValue::Str(SCHEMA_VERSION.to_string()),
                WpValue::Str("off".into()),
            ],
        )?;
        run(&*self.wpdb, &sql)?;
        Ok(true)
    }

    /// The recorded schema version; 0 when there is none.
    fn stored_version(&self) -> Result<u32, JournalError> {
        let options = self.wpdb.table_name("options");
        let sql = prepare(
            &*self.wpdb,
            &format!("SELECT option_value FROM {options} WHERE option_name = %s"),
            &[WpValue::Str(VERSION_OPTION.into())],
        )?;
        let QueryOutcome::Rows(rows) = run(&*self.wpdb, &sql)? else {
            return Ok(0);
        };
        Ok(rows
            .first()
            .and_then(|row| row.get("option_value"))
            .and_then(|value| value.as_deref())
            .and_then(|bytes| std::str::from_utf8(bytes).ok())
            .and_then(|text| text.trim().parse().ok())
            .unwrap_or(0))
    }
}

/// The journal table's prefixed name. `Wpdb::table_name` answers only for the tables wpdb declares, and an unknown
/// logical name is empty, so the blog prefix is read off the `options` table's name (`wp_2_options` is `wp_2_`).
pub(crate) fn journal_table(wpdb: &dyn Wpdb) -> Result<String, JournalError> {
    wpdb.table_name("options")
        .strip_suffix("options")
        .map(|prefix| format!("{prefix}{TABLE}"))
        .ok_or_else(|| {
            JournalError::Store("wpdb has no options table to take the prefix from".into())
        })
}

/// `Wpdb::prepare`, a missing result being a store failure.
pub(crate) fn prepare(
    wpdb: &dyn Wpdb,
    template: &str,
    args: &[WpValue],
) -> Result<Vec<u8>, JournalError> {
    wpdb.prepare(Some(template.as_bytes()), args)
        .ok_or_else(|| JournalError::Store("wpdb refused to prepare the statement".into()))
}

/// `Wpdb::query_bytes`, its error as a store failure.
pub(crate) fn run(wpdb: &dyn Wpdb, sql: &[u8]) -> Result<QueryOutcome, JournalError> {
    wpdb.query_bytes(sql)
        .map_err(|e| JournalError::Store(e.to_string()))
}
