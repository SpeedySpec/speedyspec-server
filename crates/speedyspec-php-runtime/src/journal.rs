//! The offline journal on the admin API worker (phase 5): the composition root's part.
//!
//! The worker binds the journal's ports in the container, so a plugin or a later area can rebind any of them, and
//! registers the journal's routes over a [`Replay`] built from those bindings for each request:
//!
//! - `AdminClock`: one [`AsOfClock`] per worker, the same instance the replay scopes to an entry's as-of time, so
//!   everything that reads the admin clock (the shell's `now()`) reads the entry's time while it replays;
//! - `FieldSources`: an empty [`MemoryFieldSources`]; areas register their routes' sources;
//! - `JournalStore` and `EntryTransaction`: the SQL adapters over the worker's wpdb (with a database only; without
//!   one the journal answers unavailable);
//! - `RouteRunner`: an [`AdminRouteRunner`] over the admin routes, running operation routes through the current REST
//!   server's dispatcher and registries, as a REST request would.
//!
//! After a rolled-back entry, the runtime object cache is flushed (`wp_cache_flush_runtime()`), so nothing the
//! rolled-back writes cached survives them.
//!
//! Patterns: Ports and Adapters (every port bound by its key, resolved per request); Factory (the replay, built per
//! request from the bindings); Strategy (the clock, the store, the runner).

use std::rc::Rc;

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::{Registrar, RouteRegistry};
use speedyspec_admin_journal::{
    AsOfClock, MemoryFieldSources, Replay, ReplayFactory, ReplayPorts, journal_registrar,
};
use speedyspec_admin_journal_contracts::{
    ADMIN_CLOCK, AdminClock, ENTRY_TRANSACTION, EntryTransaction, FIELD_SOURCES, FieldSources,
    JOURNAL_STORE, JournalStore, ROUTE_RUNNER, RouteRunner,
};
use speedyspec_admin_journal_sql::{SqlEntryTransaction, SqlJournalStore};
use speedyspec_admin_rest::{AdminRouteRunner, Operations};
use speedyspec_container::Container;
use speedyspec_operation_contracts::{Caller, Identity, Value};
use speedyspec_operation_php::PhpIdentity;
use speedyspec_wp_text_diff::HordeSequenceDiffer;

use crate::database::WorkerDatabase;

/// Binds the journal's ports in `container` and answers the registrar of its routes, over the admin `routes` and,
/// when there is one, `database`.
pub fn journal(
    container: &Rc<Container>,
    routes: Rc<dyn RouteRegistry>,
    database: Option<&WorkerDatabase>,
) -> Registrar {
    let clock = Rc::new(AsOfClock::system());
    let admin_clock: Rc<dyn AdminClock> = clock.clone();
    container.singleton_port::<dyn AdminClock>(ADMIN_CLOCK, move |_, _| Ok(admin_clock.clone()));
    container.singleton_port::<dyn FieldSources>(FIELD_SOURCES, |_, _| {
        Ok(Rc::new(MemoryFieldSources::default()))
    });
    if let Some(database) = database {
        let wpdb = database.wpdb.clone();
        container.singleton_port::<dyn JournalStore>(JOURNAL_STORE, move |_, _| {
            Ok(Rc::new(SqlJournalStore::new(wpdb.clone())))
        });
        let wpdb = database.wpdb.clone();
        container.singleton_port::<dyn EntryTransaction>(ENTRY_TRANSACTION, move |_, _| {
            Ok(Rc::new(SqlEntryTransaction::new(wpdb.clone())))
        });
    }
    let runner_routes = routes.clone();
    container.bind_port::<dyn RouteRunner>(ROUTE_RUNNER, move |_, _| {
        Ok(Rc::new(route_runner(runner_routes.clone())))
    });
    let factory: ReplayFactory = {
        let container = container.clone();
        let clock = clock.clone();
        Rc::new(move || replay(&container, &routes, &clock))
    };
    journal_registrar(factory, Rc::new(move || clock.now_ms()))
}

/// The replay over the bound ports; `None` while any is unbound (no database: no store).
fn replay(
    container: &Container,
    routes: &Rc<dyn RouteRegistry>,
    clock: &Rc<AsOfClock>,
) -> Option<Replay> {
    let store = optional_port::<dyn JournalStore>(container, JOURNAL_STORE).ok()??;
    let transaction =
        optional_port::<dyn EntryTransaction>(container, ENTRY_TRANSACTION).ok()??;
    let runner = optional_port::<dyn RouteRunner>(container, ROUTE_RUNNER).ok()??;
    let sources = optional_port::<dyn FieldSources>(container, FIELD_SOURCES).ok()??;
    Some(Replay::new(ReplayPorts {
        store,
        transaction,
        runner,
        routes: routes.clone(),
        sources,
        clock: clock.clone(),
        differ: Rc::new(HordeSequenceDiffer),
        after_rollback: Rc::new(speedyspec_admin_php::flush_runtime_cache),
    }))
}

/// The admin routes run in-process as the entry's user; operation routes through the current REST server, whose
/// registries hold the admin operations (none outside a request that serves REST: they answer unavailable).
fn route_runner(routes: Rc<dyn RouteRegistry>) -> AdminRouteRunner {
    let operations = speedyspec_rest_php::rest_server().ok().map(|server| {
        let registries = server.registries().clone();
        Operations::new(
            Rc::new(move |name: &str, input: Value, caller: &Caller| {
                server.call_operation(name, input, caller)
            }),
            registries.clone(),
            registries,
        )
    });
    let identity: Rc<dyn Identity> = Rc::new(PhpIdentity::new());
    AdminRouteRunner::new(routes, identity, operations)
}
