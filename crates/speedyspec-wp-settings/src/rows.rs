//! `SqlOptionRows` (Data Mapper): the options table's rows for All Settings, read as `wp-admin/options.php` reads them,
//! `$wpdb->get_results( "SELECT * FROM $wpdb->options ORDER BY option_name" )`, through the `wpdb` port (the native
//! `wpdb` over the worker's engine), never through WordPress's PHP.
//!
//! The database orders the rows: `ORDER BY option_name` under the table's collation (`utf8mb4_unicode_520_ci`, which
//! SQLite and PostgreSQL emulate), so a case-insensitive order is the database's, not a byte order sorted here. The
//! `query` filter sees WordPress's text, and the table follows `$wpdb->options` (its prefix, `switch_to_blog()`).

use std::rc::Rc;

use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpRow, Wpdb};
use speedyspec_wp_settings_contracts::{OptionRow, OptionRows, SettingsApiError};

/// The options table's rows over the `wpdb` port.
pub struct SqlOptionRows {
    wpdb: Rc<dyn Wpdb>,
}

impl SqlOptionRows {
    pub fn new(wpdb: Rc<dyn Wpdb>) -> SqlOptionRows {
        SqlOptionRows { wpdb }
    }
}

impl OptionRows for SqlOptionRows {
    /// Every row, as stored, in the database's `option_name` order. A failed query is no row, as
    /// `(array) $wpdb->get_results()` reads it; only a `query` callback's failure (which `wpdb` does not hide) fails.
    fn all(&self) -> Result<Vec<OptionRow>, SettingsApiError> {
        let sql = format!(
            "SELECT * FROM {} ORDER BY option_name",
            self.wpdb.table_name("options")
        );
        match self.wpdb.query_bytes(sql.as_bytes()) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows.iter().map(row).collect()),
            Ok(_) => Ok(Vec::new()),
            Err(WpDbError::Hook(e)) => Err(SettingsApiError::Hook(e.message)),
            Err(_) => Ok(Vec::new()),
        }
    }
}

/// `(string) $option->option_name` and `(string) $option->option_value` (`NULL` is `''`). The contract's strings
/// cannot hold bytes that are not UTF-8: each such sequence becomes U+FFFD, which the All Settings screen reads as a
/// row it must not offer to change (a lossy value posted back would overwrite the stored bytes).
fn row(row: &WpRow) -> OptionRow {
    let column = |name: &str| {
        row.fields
            .iter()
            .find(|(column, _)| column == name)
            .and_then(|(_, value)| value.as_deref())
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default()
    };
    OptionRow {
        name: column("option_name"),
        value: column("option_value"),
    }
}
