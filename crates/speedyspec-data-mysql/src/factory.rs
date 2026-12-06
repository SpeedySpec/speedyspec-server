//! The MySQL engine (Abstract Factory) and its factory for `mysql://` URLs.

use std::collections::BTreeMap;
use std::rc::Rc;

use mysql::{Opts, OptsBuilder};
use speedyspec_data::{DbError, Engine, EngineConfig, EngineFactory, EngineHandle, EngineKind};
use speedyspec_data_query::parse_one;

use crate::{MySqlStore, SessionAccess};

/// Builds MySQL engines from `mysql://user:password@host[:port]/database`, with options `socket`, `charset`
/// (default `utf8mb4`), `collate` (default: the server's) and `read_only` (`true` or `false`, default `false`).
///
/// A `read_only` engine's session is read-only (`SET SESSION TRANSACTION READ ONLY`, sent as written and read back
/// from `@@session.transaction_read_only`, or `@@session.tx_read_only` on older servers) after `SET NAMES`, as part of
/// the store's init statements: on connect, on every reconnect after a lost connection, and after every reset (which
/// clears session state). Init fails closed: a session whose init statements did not all succeed, or that does not
/// read back read-only, is dropped and never served, and the statement that needed it fails as the database being
/// unavailable. So no connection serves read-write. A write then fails in MySQL (error 1792). It guards against a
/// write by mistake (a read that writes as a side effect); SQL that sets the access mode itself
/// (`START TRANSACTION READ WRITE`) still changes it, so a read-only connection should also use a database user
/// without write privileges.
#[derive(Debug, Clone, Copy, Default)]
pub struct MySqlEngineFactory;

impl EngineFactory for MySqlEngineFactory {
    fn scheme(&self) -> &'static str {
        "mysql"
    }

    fn create(&self, config: EngineConfig) -> Result<Rc<dyn Engine>, DbError> {
        create(config, None)
    }
}

/// [`MySqlEngineFactory`]'s engines, whose stores `access` locks (Decorator, [`SessionAccess::factory`]).
pub(crate) struct LockedMySqlEngineFactory(pub(crate) SessionAccess);

impl EngineFactory for LockedMySqlEngineFactory {
    fn scheme(&self) -> &'static str {
        "mysql"
    }

    fn create(&self, config: EngineConfig) -> Result<Rc<dyn Engine>, DbError> {
        create(config, Some(self.0.clone()))
    }
}

/// An engine from `config`, its stores under `access`'s request lock when there is one.
fn create(config: EngineConfig, access: Option<SessionAccess>) -> Result<Rc<dyn Engine>, DbError> {
    let opts = Opts::from_url(&config.url)
        .map_err(|e| DbError::Config(format!("engine `{}`: {e}", config.name)))?;
    let mut builder = OptsBuilder::from_opts(opts);
    if let Some(socket) = config.options.get("socket") {
        builder = builder.socket(Some(socket.clone()));
    }
    let init = init_sql(&config.options)
        .map_err(|e| DbError::Config(format!("engine `{}`: {e}", config.name)))?;
    let read_only = read_only_option(&config.options)
        .map_err(|e| DbError::Config(format!("engine `{}`: {e}", config.name)))?;
    for sql in &init {
        parse_one(sql)?;
    }
    Ok(Rc::new(MySqlEngine {
        name: config.name,
        opts: builder.into(),
        init,
        read_only,
        access,
    }))
}

/// The SQL every session of an engine with `options` runs first: `SET NAMES`. The read-only access mode
/// ([`read_only_option`]) follows it, sent as written (`store::READ_ONLY_SESSION`).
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
    Ok(vec![names])
}

/// Whether an engine with `options` opens read-only sessions: `read_only` is `true`; absent or `false` is not, and any
/// other value is refused.
fn read_only_option(options: &BTreeMap<String, String>) -> Result<bool, String> {
    match options.get("read_only").map(String::as_str) {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        Some(_) => Err("option `read_only` must be `true` or `false`".into()),
    }
}

fn literal(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\'', "''")
}

struct MySqlEngine {
    name: String,
    opts: Opts,
    /// [`init_sql`]'s statements.
    init: Vec<String>,
    /// Whether its sessions are read-only ([`read_only_option`]).
    read_only: bool,
    /// The request lock its stores share, when it has one.
    access: Option<SessionAccess>,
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
        let store = MySqlStore::connect(&self.name, self.opts.clone(), init, self.read_only)?;
        let store = match &self.access {
            Some(access) => {
                let store = Rc::new(store.locked_by(access));
                access.track(&store);
                store
            }
            None => Rc::new(store),
        };
        Ok(EngineHandle::Sql(store))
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
        let options = options(&[("read_only", "true")]);
        let sql = emitted(&options);
        assert_eq!(sql.len(), 1, "{sql:?}");
        assert!(sql[0].starts_with("SET NAMES"), "{sql:?}");
        assert_eq!(read_only_option(&options), Ok(true));
    }

    #[test]
    fn an_engine_is_read_write_unless_asked() {
        for options in [options(&[]), options(&[("read_only", "false")])] {
            let sql = emitted(&options);
            assert_eq!(sql.len(), 1, "{sql:?}");
            assert!(sql[0].starts_with("SET NAMES"), "{sql:?}");
            assert_eq!(read_only_option(&options), Ok(false));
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
