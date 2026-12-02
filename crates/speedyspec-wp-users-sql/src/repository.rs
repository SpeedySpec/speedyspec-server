//! `SqlUserRepository` (Repository, Table Data Gateway): `wp_users` through the `wpdb` port, with WordPress's
//! statements byte for byte, because the `query` filter sees them:
//!
//! - `WP_User::get_data_by()`'s `$wpdb->prepare( "SELECT * FROM $wpdb->users WHERE $db_field = %s LIMIT 1", $value )`
//!   (class-wp-user.php L265-L270), the id passed as a string too;
//! - `cache_users()`'s `"SELECT * FROM $wpdb->users WHERE ID IN ($list)"`, the list joined with `,` (pluggable.php
//!   L142-L144).
//!
//! Rows become entities through [`UserMapper`] (Data Mapper). The table is `wpdb.table_name("users")`, read on every
//! call. A `query` callback's failure is [`UserError::Hook`], and stays in `wpdb`'s side channel for the PHP bridge;
//! every other failure is the empty answer, as `$wpdb` gives it.

use std::rc::Rc;

use speedyspec_wp_db_contracts::{QueryOutcome, WpDbError, WpRow, WpValue, Wpdb, take_hook_error};
use speedyspec_wp_users_contracts::{User, UserError, UserField, UserId, UserRepository};

use crate::UserMapper;

/// `wp_users` over `wpdb`.
pub struct SqlUserRepository {
    wpdb: Rc<dyn Wpdb>,
    engine: String,
}

/// A string argument: text when UTF-8, bytes otherwise.
fn php_string(raw: &[u8]) -> WpValue {
    match String::from_utf8(raw.to_vec()) {
        Ok(text) => WpValue::Str(text),
        Err(e) => WpValue::Bytes(e.into_bytes()),
    }
}

/// Puts a taken hook failure back in `wpdb`'s side channel for the PHP bridge; the `From` conversion records it.
fn restash(hook: impl Into<WpDbError>) {
    let _: WpDbError = hook.into();
}

impl SqlUserRepository {
    /// The repository over `wpdb`, reporting `engine` as its engine.
    pub fn new(wpdb: Rc<dyn Wpdb>, engine: &str) -> SqlUserRepository {
        SqlUserRepository {
            wpdb,
            engine: engine.to_string(),
        }
    }

    /// `$wpdb->users`, read now.
    fn table(&self) -> String {
        self.wpdb.table_name("users")
    }

    /// `$wpdb->get_results( $sql )`; a hook failure is surfaced, any other failure is no rows.
    fn rows(&self, sql: &[u8]) -> Result<Rc<Vec<WpRow>>, UserError> {
        let before = take_hook_error();
        let result = match self.wpdb.query_bytes(sql) {
            Ok(QueryOutcome::Rows(rows)) => Ok(rows),
            Ok(_) => Ok(Rc::new(Vec::new())),
            Err(WpDbError::Hook(hook)) => Err(hook),
            Err(_) => Ok(Rc::new(Vec::new())),
        };
        let during = take_hook_error();
        if let Some(before) = before {
            restash(before);
        }
        match (result, during) {
            (Err(hook), _) | (Ok(_), Some(hook)) => {
                let message = hook.message.clone();
                restash(hook);
                Err(UserError::Hook(message))
            }
            (Ok(rows), None) => Ok(rows),
        }
    }
}

impl UserRepository for SqlUserRepository {
    fn engine(&self) -> String {
        self.engine.clone()
    }

    fn find_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        let template = format!(
            "SELECT * FROM {} WHERE {} = %s LIMIT 1",
            self.table(),
            field.column()
        );
        let Some(sql) = self
            .wpdb
            .prepare(Some(template.as_bytes()), &[php_string(value)])
        else {
            return Ok(None);
        };
        self.rows(&sql)?
            .first()
            .map(UserMapper::to_entity)
            .transpose()
    }

    fn find_many(&self, ids: &[UserId]) -> Result<Vec<User>, UserError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let list = ids
            .iter()
            .map(|id| id.0.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let sql = format!("SELECT * FROM {} WHERE ID IN ({list})", self.table());
        self.rows(sql.as_bytes())?
            .iter()
            .map(UserMapper::to_entity)
            .collect()
    }
}
