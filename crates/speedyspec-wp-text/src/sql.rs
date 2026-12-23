//! `esc_sql()`: data escaped by the database connection, through the `Database` port.

use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_cqrs::{Query, QueryHandler, bind_query_handler};
use speedyspec_hooks::Value;
use speedyspec_wp_text_contracts::{Database, TextError};

/// The `esc_sql()` use case, apart from `TextApi`: it needs only the database connection.
pub struct SqlEscaping {
    database: Rc<dyn Database>,
}

impl SqlEscaping {
    /// The use case over `database`.
    ///
    /// @param database
    ///     The connection's escaping (`$wpdb->_escape()` in WordPress).
    /// @return
    ///     The use case.
    pub fn new(database: Rc<dyn Database>) -> SqlEscaping {
        SqlEscaping { database }
    }

    /// `esc_sql( $data )`: `$wpdb->_escape( $data )`.
    ///
    /// @param data
    ///     A string, or an array of them (nested arrays too).
    /// @return
    ///     The escaped data, for a quoted SQL literal.
    pub fn esc_sql(&self, data: &Value) -> Result<Value, TextError> {
        self.database.escape(data)
    }
}

/// The `EscSql` use case: `esc_sql()` as a query, so a container binding can replace its handler.
#[derive(Clone, Debug)]
pub struct EscSql {
    pub data: Value,
}

impl Query for EscSql {
    type Result = Result<Value, TextError>;
    const KEY: &'static str = "SpeedySpec\\WpText\\EscSqlHandler";
}

impl QueryHandler<EscSql> for SqlEscaping {
    fn handle(&self, query: EscSql) -> Result<Value, TextError> {
        self.esc_sql(&query.data)
    }
}

/// Binds `esc_sql()` to `escaping` in the container.
///
/// @param container
///     Where to bind it.
/// @param escaping
///     Its handler.
pub fn register_sql_escaping(container: &Container, escaping: Rc<SqlEscaping>) {
    bind_query_handler::<EscSql>(container, move |_, _| Ok(escaping.clone()));
}
