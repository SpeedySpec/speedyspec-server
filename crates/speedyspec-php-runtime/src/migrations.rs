//! Schema migrations at the release switch: speedyspec-server `POST`s the admin API release's `switch.migrate` path
//! ([`MIGRATE_PATH`]) on the new release before it goes live, and the worker answers it before PHP by running every
//! registered [`Migration`] in turn.
//!
//! The endpoint sits at the app's root beside the gate, matched as the gate matches its paths (exact, case-sensitive,
//! one optional trailing `/`, never decoded), relative to the mount speedyspec-server names. Like `gate/changes`, only
//! the server's own calls (`REMOTE_ADDR` sent, and empty) reach it; anyone else gets `404 rest_no_route`, before the
//! method is looked at. Then only `POST` runs it (anything else 405 with `Allow: POST`).
//!
//! The answer: `200 {"migrations": {"<name>": "changed" | "current"}}`, or, at the first failure (later migrations may
//! build on it, so none runs after it), `500 ss_admin_migration_failed` naming the migration. The failure's text may
//! carry SQL: it goes to the worker's log, never to the body.
//!
//! Patterns: Registry ([`SchemaMigrations`]), Command ([`Migration`], one schema change each), a Chain of Responsibility
//! link ([`MigrateEndpoint`], in the worker's pre-PHP chain) and an Adapter ([`JournalMigration`], the admin journal's
//! schema over the worker's `wpdb`).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin_journal_sql::JournalSchema;
use speedyspec_admin_shell::gate::mount_path;
use speedyspec_wp_db::NativeWpdb;

use crate::probes::{BeforePhp, EarlyAnswer};

/// The schema migrations' path, at the admin API app's root.
pub const MIGRATE_PATH: &str = "/ss-admin-api/v1/migrate";

/// One schema change: `Ok(true)` when it changed the schema, `Ok(false)` when it was already current. The error is
/// for the log only (it may hold SQL).
pub trait Migration {
    fn name(&self) -> &'static str;
    fn run(&self) -> Result<bool, String>;
}

/// The registered migrations, run in the order they were added.
#[derive(Default)]
pub struct SchemaMigrations(RefCell<Vec<Rc<dyn Migration>>>);

impl SchemaMigrations {
    /// Registers `migration` after those already added.
    pub fn add(&self, migration: Rc<dyn Migration>) {
        self.0.borrow_mut().push(migration);
    }

    /// Runs each migration in turn, each one's name and outcome; stops after the first failure.
    pub fn run_all(&self) -> Vec<(String, Result<bool, String>)> {
        let migrations = self.0.borrow().clone();
        let mut outcomes = Vec::new();
        for migration in migrations {
            let outcome = migration.run();
            let failed = outcome.is_err();
            outcomes.push((migration.name().to_string(), outcome));
            if failed {
                break;
            }
        }
        outcomes
    }
}

/// The admin journal's table (`speedyspec_admin_journal_sql::JournalSchema`), registered as `admin-journal`.
///
/// It runs before PHP, outside any request, so `wpdb` is first put back to what a new request starts from, with the
/// configured table prefix set as `wp-settings.php` sets it: whatever the previous request left (another prefix, a
/// switched blog) is not read. No PHP runs, so `wpdb` sees no multisite: the main site's tables.
pub struct JournalMigration {
    wpdb: Rc<NativeWpdb>,
}

impl JournalMigration {
    pub fn new(wpdb: Rc<NativeWpdb>) -> JournalMigration {
        JournalMigration { wpdb }
    }
}

impl Migration for JournalMigration {
    fn name(&self) -> &'static str {
        "admin-journal"
    }

    fn run(&self) -> Result<bool, String> {
        self.wpdb.reset_request();
        let prefix = self.wpdb.config().table_prefix.clone();
        self.wpdb
            .set_prefix(&prefix, true)
            .map_err(|err| err.to_string())?;
        JournalSchema::new(self.wpdb.clone())
            .migrate()
            .map_err(|err| err.to_string())
    }
}

/// `POST /ss-admin-api/v1/migrate` for the server's own calls, before PHP.
pub struct MigrateEndpoint {
    migrations: Rc<SchemaMigrations>,
    log: Box<dyn Fn(&str)>,
}

impl MigrateEndpoint {
    /// The endpoint over `migrations`; `log` gets each failure's text.
    pub fn new(migrations: Rc<SchemaMigrations>, log: Box<dyn Fn(&str)>) -> MigrateEndpoint {
        MigrateEndpoint { migrations, log }
    }

    fn run(&self) -> (u16, serde_json::Value) {
        let mut done = serde_json::Map::new();
        for (name, outcome) in self.migrations.run_all() {
            match outcome {
                Ok(changed) => {
                    let state = if changed { "changed" } else { "current" };
                    done.insert(name, state.into());
                }
                Err(why) => {
                    (self.log)(&format!("{name}: {why}"));
                    return (
                        500,
                        error(
                            "ss_admin_migration_failed",
                            "A schema migration failed. The server log has the details.",
                            500,
                            Some(name),
                        ),
                    );
                }
            }
        }
        (200, serde_json::json!({ "migrations": done }))
    }
}

fn param<'a>(params: &'a [(String, String)], name: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

impl BeforePhp for MigrateEndpoint {
    fn answer(&self, params: &[(String, String)]) -> Option<EarlyAnswer> {
        let uri = param(params, "REQUEST_URI").unwrap_or("");
        let path = uri.split('?').next().unwrap_or("");
        let path = mount_path(path, param(params, "SPEEDYSPEC_MOUNT").unwrap_or(""))?;
        if path != MIGRATE_PATH && path.strip_suffix('/') != Some(MIGRATE_PATH) {
            return None;
        }
        // Sent, and empty: only speedyspec-server's own calls know the endpoint exists.
        if param(params, "REMOTE_ADDR") != Some("") {
            let body = error(
                "rest_no_route",
                "No route was found matching the URL and request method.",
                404,
                None,
            );
            return Some(answer(404, &body, false, None));
        }
        let method = param(params, "REQUEST_METHOD").unwrap_or("");
        if method != "POST" {
            let body = error(
                "ss_admin_method_not_allowed",
                "Method not allowed.",
                405,
                None,
            );
            return Some(answer(405, &body, method == "HEAD", Some("POST")));
        }
        let (status, body) = self.run();
        Some(answer(status, &body, false, None))
    }
}

/// WordPress's REST error shape, untranslated (no PHP is running to translate it); `migration` names the one that
/// failed.
fn error(code: &str, message: &str, status: u16, migration: Option<String>) -> serde_json::Value {
    let mut data = serde_json::json!({ "status": status });
    if let Some(name) = migration {
        data["migration"] = name.into();
    }
    serde_json::json!({ "code": code, "message": message, "data": data })
}

/// JSON no cache keeps (no body for `HEAD`), with `Allow` when given.
fn answer(status: u16, body: &serde_json::Value, head: bool, allow: Option<&str>) -> EarlyAnswer {
    let mut headers = vec![
        (
            "Content-Type".to_string(),
            "application/json; charset=UTF-8".to_string(),
        ),
        ("Cache-Control".to_string(), "no-store".to_string()),
    ];
    if let Some(allow) = allow {
        headers.push(("Allow".to_string(), allow.to_string()));
    }
    EarlyAnswer {
        status,
        headers,
        body: if head {
            Vec::new()
        } else {
            serde_json::to_vec(body).unwrap_or_default()
        },
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use super::{BeforePhp, MIGRATE_PATH, MigrateEndpoint, Migration, SchemaMigrations};

    /// A migration that answers `outcome` and counts its runs.
    struct Fake {
        name: &'static str,
        outcome: Result<bool, String>,
        runs: Cell<u32>,
    }

    impl Migration for Fake {
        fn name(&self) -> &'static str {
            self.name
        }

        fn run(&self) -> Result<bool, String> {
            self.runs.set(self.runs.get() + 1);
            self.outcome.clone()
        }
    }

    fn fake(name: &'static str, outcome: Result<bool, String>) -> Rc<Fake> {
        Rc::new(Fake {
            name,
            outcome,
            runs: Cell::new(0),
        })
    }

    fn server_post(uri: &str) -> Vec<(String, String)> {
        vec![
            ("REQUEST_METHOD".into(), "POST".into()),
            ("REQUEST_URI".into(), uri.into()),
            ("REMOTE_ADDR".into(), String::new()),
        ]
    }

    fn endpoint(migrations: Rc<SchemaMigrations>) -> (MigrateEndpoint, Rc<RefCell<Vec<String>>>) {
        let logged = Rc::new(RefCell::new(Vec::new()));
        let sink = logged.clone();
        let endpoint = MigrateEndpoint::new(
            migrations,
            Box::new(move |line: &str| sink.borrow_mut().push(line.to_string())),
        );
        (endpoint, logged)
    }

    fn json(body: &[u8]) -> serde_json::Value {
        serde_json::from_slice(body).unwrap()
    }

    #[test]
    fn runs_in_order_and_stops_at_the_first_failure() {
        let migrations = SchemaMigrations::default();
        let (a, b, c) = (
            fake("a", Ok(true)),
            fake("b", Err("boom".into())),
            fake("c", Ok(false)),
        );
        migrations.add(a.clone());
        migrations.add(b.clone());
        migrations.add(c.clone());
        assert_eq!(
            migrations.run_all(),
            [
                ("a".to_string(), Ok(true)),
                ("b".to_string(), Err("boom".to_string()))
            ]
        );
        assert_eq!((a.runs.get(), b.runs.get(), c.runs.get()), (1, 1, 0));
    }

    #[test]
    fn reports_each_migration() {
        let migrations = Rc::new(SchemaMigrations::default());
        migrations.add(fake("admin-journal", Ok(true)));
        migrations.add(fake("other", Ok(false)));
        let (endpoint, logged) = endpoint(migrations);
        let answer = endpoint.answer(&server_post(MIGRATE_PATH)).unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(
            json(&answer.body),
            serde_json::json!({"migrations": {"admin-journal": "changed", "other": "current"}})
        );
        assert!(logged.borrow().is_empty());
    }

    #[test]
    fn failure_names_the_migration_and_logs_the_error() {
        let migrations = Rc::new(SchemaMigrations::default());
        migrations.add(fake("first", Ok(false)));
        migrations.add(fake(
            "admin-journal",
            Err("SELECT option_value FROM wp_options: Table 'wp.wp_options' doesn't exist".into()),
        ));
        let (endpoint, logged) = endpoint(migrations);
        let answer = endpoint.answer(&server_post(MIGRATE_PATH)).unwrap();
        assert_eq!(answer.status, 500);
        let body = json(&answer.body);
        assert_eq!(body["code"], "ss_admin_migration_failed");
        assert_eq!(body["data"]["migration"], "admin-journal");
        let text = String::from_utf8(answer.body).unwrap();
        assert!(
            !text.contains("SELECT") && !text.contains("wp_options"),
            "{text}"
        );
        assert_eq!(
            *logged.borrow(),
            [
                "admin-journal: SELECT option_value FROM wp_options: Table 'wp.wp_options' doesn't exist"
            ]
        );
    }

    #[test]
    fn only_the_path_under_the_mount() {
        let (endpoint, _) = endpoint(Rc::new(SchemaMigrations::default()));
        let mut mounted = server_post("/admin-api/ss-admin-api/v1/migrate/");
        mounted.push(("SPEEDYSPEC_MOUNT".into(), "/admin-api/".into()));
        assert_eq!(endpoint.answer(&mounted).unwrap().status, 200);
        assert!(
            endpoint
                .answer(&server_post("/ss-admin-api/v1/migrate?x=1"))
                .is_some()
        );
        for uri in [
            "/ss-admin-api/v1/migrate//",
            "/ss-admin-api/v1/migratex",
            "/SS-ADMIN-API/v1/migrate",
            "/wp-json/ss-admin-api/v1/migrate",
            "/ss-admin-api/v1/%6Digrate",
        ] {
            assert!(endpoint.answer(&server_post(uri)).is_none(), "{uri}");
        }
    }

    /// The release manifest the admin API ships migrates at this path, and lists it as internal.
    #[test]
    fn manifest_names_the_migrate_path() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../release/admin-api/speedyspec-release.json");
        let manifest: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(manifest["php"]["switch"]["migrate"], MIGRATE_PATH);
        assert!(
            manifest["php"]["internal"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p == MIGRATE_PATH)
        );
    }
}
