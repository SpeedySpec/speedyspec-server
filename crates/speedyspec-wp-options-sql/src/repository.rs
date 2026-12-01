//! `SqlOptionRepository` (Repository, one `$wpdb` statement per method): each method sends the statement `option.php`
//! sends for the same call, byte for byte, because the `query` filter, `$wpdb->last_query` and `$wpdb->queries` see
//! its text. The reads and the `INSERT ... ON DUPLICATE KEY UPDATE` go through `wpdb::prepare` with WordPress's own
//! template; the `UPDATE`s and `DELETE` of `update_option()` and `delete_option()` go through `$wpdb->update` and
//! `$wpdb->delete`, so `wpdb` writes their backticked text and checks their fields. The generic query builder writes
//! its own spacing and quoting, so it is used only for the two statements WordPress has no counterpart for: the
//! compare-and-swap of [`OptionRepository::update_if`] and the plain `INSERT` of
//! [`OptionRepository::add_if_absent`] (the conditional writes cron uses).
//!
//! Every statement names the table `wpdb` names now, so `set_blog_id` is followed.

use std::rc::Rc;

use speedyspec_data::DbValue;
use speedyspec_data_query::{Partial, Query};
use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpRow, WpValue, Wpdb};
use speedyspec_wp_options::Option as OptionEntity;
use speedyspec_wp_options::{
    Autoload, OptionName, OptionRepository, OptionsError, SerializedValue,
};

use crate::like::like_prefix;
use crate::mapper::value;

pub struct SqlOptionRepository {
    wpdb: Rc<dyn Wpdb>,
    engine: String,
}

/// A failure `wpdb` hides is the empty answer; a hook's failure (a PHP exception from a `query` callback) is not.
enum Outcome {
    Rows(Rc<Vec<WpRow>>),
    Affected(u64),
    Hidden,
}

fn field(row: &WpRow, name: &str) -> Option<Vec<u8>> {
    row.fields
        .iter()
        .find(|(n, _)| n == name)
        .and_then(|(_, v)| v.clone())
}

fn text(b: Vec<u8>) -> String {
    String::from_utf8_lossy(&b).into_owned()
}

fn str_arg(s: &str) -> WpValue {
    WpValue::Str(s.to_string())
}

/// `implode( ',', array_fill( 0, $n, '%s' ) )`.
fn placeholders(n: usize) -> String {
    vec!["%s"; n].join(",")
}

/// What `$wpdb->update` or `$wpdb->delete` answers: the affected rows, 0 where it returns false; a hook's failure (a
/// PHP exception from a `query` callback) travels on.
fn written(result: Result<u64, WpDbError>) -> Result<u64, OptionsError> {
    match result {
        Ok(n) => Ok(n),
        Err(WpDbError::Hook(e)) => Err(OptionsError::Hook(e)),
        Err(_) => Ok(0),
    }
}

impl SqlOptionRepository {
    pub fn new(wpdb: Rc<dyn Wpdb>, engine: String) -> SqlOptionRepository {
        SqlOptionRepository { wpdb, engine }
    }

    fn table(&self) -> String {
        self.wpdb.table_name("options")
    }

    /// What the database answers to `SELECT option_name FROM $wpdb->options WHERE option_name LIKE %s`, with
    /// `$wpdb->esc_like( $prefix ) . '%'` as WordPress writes its own prefix searches: `_` and `%` in `prefix` are
    /// literal, and case follows the column's collation. A statement `wpdb` refuses or the database fails is an
    /// error, never an empty answer, so a listing never reports success over a failure.
    pub fn names_like_prefix(&self, prefix: &str) -> Result<Vec<String>, OptionsError> {
        let template = format!(
            "SELECT option_name FROM {} WHERE option_name LIKE %s",
            self.table()
        );
        let sql = self
            .wpdb
            .prepare(Some(template.as_bytes()), &[str_arg(&like_prefix(prefix))])
            .ok_or_else(|| OptionsError::Db("wpdb refused the option listing".into()))?;
        match self.wpdb.query_bytes(&sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows
                .iter()
                .filter_map(|r| field(r, "option_name").map(text))
                .collect()),
            Ok(_) => Ok(Vec::new()),
            Err(WpDbError::Hook(e)) => Err(OptionsError::Hook(e)),
            Err(e) => Err(OptionsError::Db(format!(
                "the option listing failed: {}",
                e.last_error()
            ))),
        }
    }

    fn send_with(
        &self,
        quiet: bool,
        query: impl FnOnce(&dyn Wpdb) -> Result<QueryOutcome, WpDbError>,
    ) -> Result<Outcome, OptionsError> {
        let previous = quiet.then(|| self.wpdb.suppress_errors(true));
        let result = query(&*self.wpdb);
        if let Some(previous) = previous {
            self.wpdb.suppress_errors(previous);
        }
        match result {
            Ok(QueryOutcome::Rows(rows)) => Ok(Outcome::Rows(rows)),
            Ok(QueryOutcome::Affected { rows, .. }) => Ok(Outcome::Affected(rows)),
            Ok(QueryOutcome::Done) => Ok(Outcome::Affected(0)),
            Err(WpDbError::Hook(e)) => Err(OptionsError::Hook(e)),
            Err(_) => Ok(Outcome::Hidden),
        }
    }

    /// `$wpdb->get_results( $wpdb->prepare( $template, ...$args ) )`: no rows where `wpdb` answers null (`prepare`
    /// refusing the template included).
    fn prepared(
        &self,
        template: &str,
        args: &[WpValue],
        quiet: bool,
    ) -> Result<Rc<Vec<WpRow>>, OptionsError> {
        let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), args) else {
            return Ok(Rc::new(Vec::new()));
        };
        self.raw(&sql, quiet)
    }

    /// `$wpdb->get_results( $sql )` for text WordPress builds without `prepare`.
    fn raw(&self, sql: &[u8], quiet: bool) -> Result<Rc<Vec<WpRow>>, OptionsError> {
        Ok(match self.send_with(quiet, |wpdb| wpdb.query_bytes(sql))? {
            Outcome::Rows(rows) => rows,
            _ => Rc::new(Vec::new()),
        })
    }

    /// `$wpdb->query( $wpdb->prepare( $template, ...$args ) )`: the affected rows, 0 where `wpdb` returns false.
    fn prepared_affected(&self, template: &str, args: &[WpValue]) -> Result<u64, OptionsError> {
        let Some(sql) = self.wpdb.prepare(Some(template.as_bytes()), args) else {
            return Ok(0);
        };
        Ok(
            match self.send_with(false, |wpdb| wpdb.query_bytes(&sql))? {
                Outcome::Affected(n) => n,
                _ => 0,
            },
        )
    }

    /// One `autoload` read by name, through `template` (`update_option()`'s or `delete_option()`'s).
    fn autoload_row(
        &self,
        template: &str,
        name: &OptionName,
    ) -> Result<Option<Autoload>, OptionsError> {
        let rows = self.prepared(template, &[str_arg(name.as_str())], false)?;
        Ok(rows
            .first()
            .map(|r| Autoload::parse(&field(r, "autoload").map(text).unwrap_or_default())))
    }

    fn pairs(rows: &[WpRow]) -> Vec<(String, SerializedValue)> {
        rows.iter()
            .filter_map(|r| {
                Some((
                    text(field(r, "option_name")?),
                    SerializedValue::new(field(r, "option_value").unwrap_or_default()),
                ))
            })
            .collect()
    }

    /// `wpdb::process_fields` over the fields an `update` or `delete` sends; false where `wpdb` would return false.
    fn fields_pass(&self, table: &str, data: &[(String, WpValue)]) -> Result<bool, OptionsError> {
        match self.wpdb.process_fields(table, data, None) {
            Ok(_) => Ok(true),
            Err(WpDbError::Hook(e)) => Err(OptionsError::Hook(e)),
            Err(_) => Ok(false),
        }
    }
}

/// Why a compare-and-swap statement failed, with the size limit named when the server refused it for its size.
fn swap_failed(message: &str) -> String {
    let lower = message.to_ascii_lowercase();
    if lower.contains("max_allowed_packet") || lower.contains("packet bigger") {
        format!(
            "the compare-and-swap statement is bigger than the server's max_allowed_packet (it carries the \
             expected value as hex, twice its size, and the new value): {message}"
        )
    } else {
        format!("the compare-and-swap statement failed: {message}")
    }
}

fn wp(value: &SerializedValue) -> WpValue {
    value.to_value()
}

impl OptionRepository for SqlOptionRepository {
    fn engine(&self) -> String {
        self.engine.clone()
    }

    /// `get_option()`: `SELECT option_value FROM $wpdb->options WHERE option_name = %s LIMIT 1`.
    fn value(
        &self,
        name: &OptionName,
        quiet: bool,
    ) -> Result<Option<SerializedValue>, OptionsError> {
        let template = format!(
            "SELECT option_value FROM {} WHERE option_name = %s LIMIT 1",
            self.table()
        );
        let rows = self.prepared(&template, &[str_arg(name.as_str())], quiet)?;
        Ok(rows
            .first()
            .map(|r| SerializedValue::new(field(r, "option_value").unwrap_or_default())))
    }

    /// `update_option()`: `SELECT autoload FROM $wpdb->options WHERE option_name = %s LIMIT 1`.
    fn autoload_of(&self, name: &OptionName) -> Result<Option<Autoload>, OptionsError> {
        let template = format!(
            "SELECT autoload FROM {} WHERE option_name = %s LIMIT 1",
            self.table()
        );
        self.autoload_row(&template, name)
    }

    /// `delete_option()`: `SELECT autoload FROM $wpdb->options WHERE option_name = %s`, with no `LIMIT`.
    fn autoload_before_delete(&self, name: &OptionName) -> Result<Option<Autoload>, OptionsError> {
        let template = format!(
            "SELECT autoload FROM {} WHERE option_name = %s",
            self.table()
        );
        self.autoload_row(&template, name)
    }

    /// `wp_prime_option_caches()`: `SELECT option_name, option_value FROM $wpdb->options WHERE option_name IN
    /// (%s,%s)`.
    fn values_of(&self, names: &[String]) -> Result<Vec<(String, SerializedValue)>, OptionsError> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let template = format!(
            "SELECT option_name, option_value FROM {} WHERE option_name IN ({})",
            self.table(),
            placeholders(names.len())
        );
        let args: Vec<WpValue> = names.iter().map(|n| str_arg(n)).collect();
        Ok(Self::pairs(&self.prepared(&template, &args, false)?))
    }

    /// `wp_load_alloptions()`: `"... WHERE autoload IN ( '" . implode( "', '", esc_sql( $values ) ) . "' )"`.
    /// `prepare` writes each value as `esc_sql` does, quoted, so a `%s` per value joined by `, ` gives the same text;
    /// no values is `IN ( '' )`, as `implode` of nothing is.
    fn autoloaded(
        &self,
        values: &[String],
    ) -> Result<Vec<(String, SerializedValue)>, OptionsError> {
        let table = self.table();
        let rows = if values.is_empty() {
            let sql =
                format!("SELECT option_name, option_value FROM {table} WHERE autoload IN ( '' )");
            self.raw(sql.as_bytes(), true)?
        } else {
            let template = format!(
                "SELECT option_name, option_value FROM {table} WHERE autoload IN ( {} )",
                vec!["%s"; values.len()].join(", ")
            );
            let args: Vec<WpValue> = values.iter().map(|v| str_arg(v)).collect();
            self.prepared(&template, &args, true)?
        };
        Ok(Self::pairs(&rows))
    }

    /// `wp_load_alloptions()`'s fallback: `SELECT option_name, option_value FROM $wpdb->options`.
    fn all(&self) -> Result<Vec<(String, SerializedValue)>, OptionsError> {
        let sql = format!("SELECT option_name, option_value FROM {}", self.table());
        Ok(Self::pairs(&self.raw(sql.as_bytes(), true)?))
    }

    /// [`SqlOptionRepository::names_like_prefix`], filtered again byte for byte, since the column's collation
    /// ignores case. A failed statement is an error, never an empty listing.
    fn names_with_prefix(&self, prefix: &str) -> Result<Vec<String>, OptionsError> {
        Ok(self
            .names_like_prefix(prefix)?
            .into_iter()
            .filter(|n| n.starts_with(prefix))
            .collect())
    }

    /// `wp_set_option_autoload_values()`: `SELECT option_name FROM $wpdb->options WHERE autoload != '%s' AND
    /// option_name IN (%s,..) OR ..`, one clause per group (`prepare` strips the quotes around `'%s'`). The database
    /// compares, as WordPress's does.
    fn needing_autoload_change(
        &self,
        groups: &[(Autoload, Vec<String>)],
    ) -> Result<Vec<String>, OptionsError> {
        let groups: Vec<&(Autoload, Vec<String>)> = groups
            .iter()
            .filter(|(_, names)| !names.is_empty())
            .collect();
        if groups.is_empty() {
            return Ok(Vec::new());
        }
        let mut clauses = Vec::new();
        let mut args = Vec::new();
        for (autoload, names) in groups {
            clauses.push(format!(
                "autoload != '%s' AND option_name IN ({})",
                placeholders(names.len())
            ));
            args.push(str_arg(autoload.as_str()));
            args.extend(names.iter().map(|n| str_arg(n)));
        }
        let template = format!(
            "SELECT option_name FROM {} WHERE {}",
            self.table(),
            clauses.join(" OR ")
        );
        let rows = self.prepared(&template, &args, false)?;
        Ok(rows
            .iter()
            .filter_map(|r| field(r, "option_name").map(text))
            .collect())
    }

    /// `wp_set_option_autoload_values()`: `UPDATE $wpdb->options SET autoload = %s WHERE option_name IN (%s,..)`.
    fn set_autoload(&self, names: &[String], autoload: &Autoload) -> Result<u64, OptionsError> {
        if names.is_empty() {
            return Ok(0);
        }
        let template = format!(
            "UPDATE {} SET autoload = %s WHERE option_name IN ({})",
            self.table(),
            placeholders(names.len())
        );
        let mut args = vec![str_arg(autoload.as_str())];
        args.extend(names.iter().map(|n| str_arg(n)));
        self.prepared_affected(&template, &args)
    }

    /// `add_option()`: ``INSERT INTO `$wpdb->options` (`option_name`, `option_value`, `autoload`) VALUES (%s, %s,
    /// %s) ON DUPLICATE KEY UPDATE ...``. `wpdb::query` refuses it, sending nothing, when it holds text the table's
    /// charset cannot hold.
    fn add(&self, option: &OptionEntity) -> Result<u64, OptionsError> {
        let template = format!(
            "INSERT INTO `{}` (`option_name`, `option_value`, `autoload`) VALUES (%s, %s, %s) ON DUPLICATE KEY \
             UPDATE `option_name` = VALUES(`option_name`), `option_value` = VALUES(`option_value`), `autoload` = \
             VALUES(`autoload`)",
            self.table()
        );
        let args = [
            str_arg(option.name.as_str()),
            wp(&option.value),
            str_arg(option.autoload.as_str()),
        ];
        self.prepared_affected(&template, &args)
    }

    /// `update_option()`: `$wpdb->update( $wpdb->options, $update_args, array( 'option_name' => $option ) )`, the
    /// value first and the autoload when given. `value` `None` writes SQL `NULL`.
    fn update(
        &self,
        name: &OptionName,
        value: Option<&SerializedValue>,
        autoload: Option<&Autoload>,
    ) -> Result<u64, OptionsError> {
        let mut data = vec![("option_value".to_string(), value.map_or(WpValue::Null, wp))];
        if let Some(a) = autoload {
            data.push(("autoload".to_string(), str_arg(a.as_str())));
        }
        let condition = [("option_name".to_string(), str_arg(name.as_str()))];
        written(
            self.wpdb
                .update(&self.table(), &data, &condition, None, None),
        )
    }

    /// The compare is `CAST(CONVERT(option_value USING <connection charset>) AS BINARY) = X'<hex of the expected
    /// bytes>'`: `option_value`'s case- and accent-insensitive collation would let a plain `=` match different bytes,
    /// and the builder cannot bind a parameter inside a raw fragment. The binary cast compares the bytes themselves,
    /// as the client reads them. It needs no hash function: MySQL 9 has no `MD5()`, and `SHA2()` is NULL on a server
    /// built without SSL.
    ///
    /// The statement carries the expected value as hex (twice its size) and the new value, so it must fit the
    /// server's `max_allowed_packet`. A statement the database refuses, that one included, is an error, never 0: a
    /// lost race and a failed statement must not look alike. What `wpdb` refuses before sending stays its `false`, 0.
    fn update_if(
        &self,
        name: &OptionName,
        expected: &SerializedValue,
        value: Option<&SerializedValue>,
        autoload: Option<&Autoload>,
    ) -> Result<u64, OptionsError> {
        let table = self.table();
        let mut data = vec![("option_value".to_string(), value.map_or(WpValue::Null, wp))];
        if let Some(a) = autoload {
            data.push(("autoload".to_string(), WpValue::Str(a.as_str().to_string())));
        }
        let condition = vec![(
            "option_name".to_string(),
            WpValue::Str(name.as_str().to_string()),
        )];
        if !self.fields_pass(&table, &data)? || !self.fields_pass(&table, &condition)? {
            return Ok(0);
        }
        let hex: String = expected
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect();
        // The expected bytes are what the client read, in the connection's charset; the column may hold another
        // (a latin1 table), so the stored value is converted to the connection's charset before the compare.
        let charset = self.wpdb.charset();
        let stored = if !charset.is_empty()
            && charset
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            format!("CONVERT(option_value USING {charset})")
        } else {
            "option_value".to_string()
        };
        // Hex digits only: safe to inline.
        let compare = Partial::expr(&format!("CAST({stored} AS BINARY) = X'{hex}'"))
            .map_err(|e| OptionsError::Db(e.to_string()))?;
        let mut query = Query::update(&table);
        query.set("option_value", value.map_or(DbValue::Null, self::value_of));
        if let Some(a) = autoload {
            query.set("autoload", a.as_str());
        }
        query.where_eq("option_name", name.as_str());
        query.and_where(compare);
        let stmt = query.build().map_err(|e| OptionsError::Db(e.to_string()))?;
        match self.wpdb.query_statement(stmt) {
            Ok(QueryOutcome::Affected { rows, .. }) => Ok(rows),
            Ok(_) => Ok(0),
            Err(WpDbError::Hook(e)) => Err(OptionsError::Hook(e)),
            Err(e @ WpDbError::Db(_)) => Err(OptionsError::Db(swap_failed(&e.last_error()))),
            // What `wpdb` refuses before sending (text its charset cannot hold, `ready` false) is its `false`.
            Err(_) => Ok(0),
        }
    }

    /// A plain `INSERT`: a duplicate name is 0 rows (MySQL's `INSERT IGNORE`), never an update. Only the unique
    /// key's refusal is 0; any other failure (a missing table, a lost connection, text `wpdb` refuses) is an error,
    /// so a failed insert never looks like a lost race.
    fn add_if_absent(&self, option: &OptionEntity) -> Result<u64, OptionsError> {
        if self.value(&option.name, true)?.is_some() {
            return Ok(0);
        }
        let columns = ["option_name", "option_value", "autoload"];
        let stmt = Query::insert_into(&self.table(), &columns)
            .values(crate::OptionMapper::to_values(option))
            .build()
            .map_err(|e| OptionsError::Db(e.to_string()))?;
        match self.wpdb.query_statement(stmt) {
            Ok(QueryOutcome::Affected { rows, .. }) => Ok(rows),
            Ok(_) => Ok(0),
            Err(WpDbError::Hook(e)) => Err(OptionsError::Hook(e)),
            // A concurrent insert of the same name loses on the unique key.
            Err(WpDbError::Db(speedyspec_data::DbError::Constraint { .. })) => Ok(0),
            Err(e) => Err(OptionsError::Db(format!(
                "the insert failed: {}",
                e.last_error()
            ))),
        }
    }

    /// `delete_option()`: `$wpdb->delete( $wpdb->options, array( 'option_name' => $option ) )`.
    fn remove(&self, name: &OptionName) -> Result<u64, OptionsError> {
        let condition = [("option_name".to_string(), str_arg(name.as_str()))];
        written(self.wpdb.delete(&self.table(), &condition, None))
    }
}

fn value_of(v: &SerializedValue) -> DbValue {
    value(v)
}
