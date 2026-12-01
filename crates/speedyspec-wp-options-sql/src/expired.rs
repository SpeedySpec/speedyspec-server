//! `SqlExpiredTransients` (one `$wpdb` statement per method): `delete_expired_transients()`'s multi-table `DELETE`s,
//! through `wpdb::prepare` with WordPress's templates byte for byte (their line breaks and tab indents included, which
//! differ between the first statement and the other two), so the `query` filter sees WordPress's text.

use std::rc::Rc;

use speedyspec_data::DbError;
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpValue, Wpdb};
use speedyspec_wp_options::{ExpiredTransients, TransientPrefix};

pub struct SqlExpiredTransients {
    wpdb: Rc<dyn Wpdb>,
}

/// `$wpdb->esc_like( $text ) . '%'`.
fn like_prefix(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        if matches!(c, '_' | '%' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('%');
    out
}

impl SqlExpiredTransients {
    pub fn new(wpdb: Rc<dyn Wpdb>) -> SqlExpiredTransients {
        SqlExpiredTransients { wpdb }
    }

    /// WordPress's statement over `table`'s `name`/`value` columns for `prefix`, `now` bound. `indent` is the tabs
    /// `option.php` indents the template's later lines with: three for `_transient_`, four for the two site-transient
    /// statements.
    fn purge(
        &self,
        table: &str,
        name: &str,
        value: &str,
        prefix: TransientPrefix,
        now: i64,
    ) -> Result<u64, DbError> {
        let timeout = prefix.timeout();
        // SUBSTRING is 1-based: the name after the prefix starts one past its length.
        let start = prefix.value().len() + 1;
        let indent = match prefix {
            TransientPrefix::Transient => "\t\t\t",
            TransientPrefix::SiteTransient => "\t\t\t\t",
        };
        let template = format!(
            "DELETE a, b FROM {table} a, {table} b\n\
             {indent}WHERE a.{name} LIKE %s\n\
             {indent}AND a.{name} NOT LIKE %s\n\
             {indent}AND b.{name} = CONCAT( '{timeout}', SUBSTRING( a.{name}, {start} ) )\n\
             {indent}AND b.{value} < %d"
        );
        let args = [
            WpValue::Str(like_prefix(prefix.value())),
            WpValue::Str(like_prefix(timeout)),
            WpValue::Int(now),
        ];
        let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), &args) else {
            return Ok(0);
        };
        match self.wpdb.query_bytes(&sql) {
            Ok(QueryOutcome::Affected { rows, .. }) => Ok(rows),
            Ok(_) => Ok(0),
            Err(WpDbError::Hook(e)) => Err(DbError::Engine {
                engine: "wpdb".into(),
                code: Some("hook".into()),
                message: e.to_string(),
            }),
            // `$wpdb->query` returns false; `delete_expired_transients()` ignores it.
            Err(_) => Ok(0),
        }
    }
}

impl ExpiredTransients for SqlExpiredTransients {
    fn purge_options(&self, prefix: TransientPrefix, now: i64) -> Result<u64, DbError> {
        let table = self.wpdb.table_name("options");
        self.purge(&table, "option_name", "option_value", prefix, now)
    }

    fn purge_sitemeta(&self, now: i64) -> Result<u64, DbError> {
        let table = self.wpdb.table_name("sitemeta");
        self.purge(
            &table,
            "meta_key",
            "meta_value",
            TransientPrefix::SiteTransient,
            now,
        )
    }
}
