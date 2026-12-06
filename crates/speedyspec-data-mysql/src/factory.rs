//! The MySQL engine (Abstract Factory) and its factory for `mysql://` URLs.

use std::collections::BTreeMap;
use std::rc::Rc;

use mysql::{Opts, OptsBuilder};
use speedyspec_data::{DbError, Engine, EngineConfig, EngineFactory, EngineHandle, EngineKind};
use speedyspec_data_query::parse_one;

use crate::MySqlStore;

/// Builds MySQL engines from `mysql://user:password@host[:port]/database`, with options `socket`, `charset`
/// (default `utf8mb4`), `collate` (default: the server's) and `read_only` (`true` or `false`, default `false`).
///
/// A `read_only` engine's session is read-only (MySQL's `SET SESSION TRANSACTION READ ONLY`, written as
/// [`READ_ONLY_SESSION`]) after `SET NAMES`, as part of the store's init statements: on connect, on every reconnect
/// after a lost connection, and after every reset (which clears session state), so no pooled or replaced connection is
/// ever read-write. A write then fails in MySQL (error 1792). It guards against a write by mistake (a read that writes
/// as a side effect); SQL that sets the access mode itself (`START TRANSACTION READ WRITE`) still changes it, so a
/// read-only connection should also use a database user without write privileges.
#[derive(Debug, Clone, Copy, Default)]
pub struct MySqlEngineFactory;

impl EngineFactory for MySqlEngineFactory {
    fn scheme(&self) -> &'static str {
        "mysql"
    }

    fn create(&self, config: EngineConfig) -> Result<Rc<dyn Engine>, DbError> {
        let opts = Opts::from_url(&config.url)
            .map_err(|e| DbError::Config(format!("engine `{}`: {e}", config.name)))?;
        let mut builder = OptsBuilder::from_opts(opts);
        if let Some(socket) = config.options.get("socket") {
            builder = builder.socket(Some(socket.clone()));
        }
        let init = init_sql(&config.options)
            .map_err(|e| DbError::Config(format!("engine `{}`: {e}", config.name)))?;
        for sql in &init {
            parse_one(sql)?;
        }
        Ok(Rc::new(MySqlEngine {
            name: config.name,
            opts: builder.into(),
            init,
        }))
    }
}

/// The session's access mode, read-only: `SET SESSION TRANSACTION READ ONLY` as a variable, because the SQL parser
/// reads that statement's `SESSION` as nothing and would send `SET TRANSACTION READ ONLY`, which sets only the next
/// transaction. `transaction_read_only` is MySQL's since 5.7.20 and MariaDB's since 11.1; a server without it refuses
/// the session, so a read-only engine never opens read-write.
pub(crate) const READ_ONLY_SESSION: &str = "SET SESSION transaction_read_only = 1";

/// The SQL every session of an engine with `options` runs first: `SET NAMES`, then the read-only access mode when
/// `read_only` is `true`. Any other `read_only` value is refused.
fn init_sql(options: &BTreeMap<String, String>) -> Result<Vec<String>, String> {
    let charset = options.get("charset").map_or("utf8mb4", String::as_str);
    let names = match options.get("collate").filter(|c| !c.is_empty()) {
        Some(collate) => format!(
            "SET NAMES '{}' COLLATE '{}'",
            literal(charset),
            literal(collate)
        ),
        None => format!("SET NAMES '{}'", literal(charset)),
    };
    let read_only = match options.get("read_only").map(String::as_str) {
        None | Some("false") => false,
        Some("true") => true,
        Some(_) => return Err("option `read_only` must be `true` or `false`".into()),
    };
    let mut init = vec![names];
    if read_only {
        init.push(READ_ONLY_SESSION.into());
    }
    Ok(init)
}

fn literal(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "''")
}

struct MySqlEngine {
    name: String,
    opts: Opts,
    /// [`init_sql`]'s statements.
    init: Vec<String>,
}

impl Engine for MySqlEngine {
    fn name(&self) -> &str {
        &self.name
    }

    fn kind(&self) -> EngineKind {
        EngineKind::MySql
    }

    fn open(&self) -> Result<EngineHandle, DbError> {
        let init = self
            .init
            .iter()
            .map(|sql| parse_one(sql))
            .collect::<Result<Vec<_>, _>>()?;
        let store = MySqlStore::connect(&self.name, self.opts.clone(), init)?;
        Ok(EngineHandle::Sql(Rc::new(store)))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use speedyspec_data::{Dialect, Prepared};

    use super::*;
    use crate::MySqlDialect;

    fn options(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    /// The SQL each init statement emits, as the store runs it.
    fn emitted(options: &BTreeMap<String, String>) -> Vec<String> {
        init_sql(options)
            .unwrap()
            .iter()
            .map(
                |sql| match MySqlDialect.prepare(&parse_one(sql).unwrap()).unwrap() {
                    Prepared::Sql(mut sql) => sql.remove(0).sql,
                    other => panic!("{other:?}"),
                },
            )
            .collect()
    }

    #[test]
    fn a_read_only_engine_opens_a_read_only_session_after_its_names() {
        let sql = emitted(&options(&[("read_only", "true")]));
        assert_eq!(sql.len(), 2, "{sql:?}");
        assert!(sql[0].starts_with("SET NAMES"), "{sql:?}");
        // Exactly as written: the session's access mode, not the next transaction's.
        assert_eq!(sql[1], "SET SESSION transaction_read_only = 1", "{sql:?}");
    }

    #[test]
    fn an_engine_is_read_write_unless_asked() {
        for options in [options(&[]), options(&[("read_only", "false")])] {
            let sql = emitted(&options);
            assert_eq!(sql.len(), 1, "{sql:?}");
            assert!(sql[0].starts_with("SET NAMES"), "{sql:?}");
        }
    }

    #[test]
    fn any_other_read_only_value_is_refused() {
        for bad in ["1", "yes", "TRUE", ""] {
            let refused = MySqlEngineFactory.create(EngineConfig {
                name: "default".into(),
                url: "mysql://u:p@localhost/db".into(),
                options: options(&[("read_only", bad)]),
            });
            match refused {
                Err(DbError::Config(message)) => {
                    assert!(message.contains("read_only"), "{message}");
                    assert!(!message.contains(":p@"), "{message}");
                }
                Err(other) => panic!("{bad:?}: {other:?}"),
                Ok(_) => panic!("{bad:?} was accepted"),
            }
        }
    }
}
