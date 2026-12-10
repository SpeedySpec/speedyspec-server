//! The offline journal on the admin API worker (phase 5): the composition root's part.
//!
//! The worker binds the journal's ports in the container, so a plugin or a later area can rebind any of them, and
//! registers the journal's routes over a [`Replay`] built from those bindings for each request:
//!
//! - `AdminClock`: one [`AsOfClock`] per worker, the same instance the replay scopes to an entry's as-of time, so
//!   everything that reads the admin clock (the shell's `now()`) reads the entry's time while it replays;
//! - `FieldSources`: an empty [`MemoryFieldSources`]; areas register their routes' sources;
//! - `JournalStore` and `EntryTransaction`: the SQL adapters over the worker's wpdb (the worker registers the journal
//!   only with a database);
//! - `RouteRunner`: an [`AdminRouteRunner`] over the admin routes, sending each entry's REST request through the
//!   current REST server's whole pipeline (`RestServer::dispatch_batched`), hooks included, as the request over HTTP would.
//!
//! After a rolled-back entry, the runtime object cache is flushed (`wp_cache_flush_runtime()`), so nothing the
//! rolled-back writes cached survives them. Claims and records are stamped with the system clock when they happen,
//! and the journal's own failures go to `error_log()`.
//!
//! Patterns: Ports and Adapters (every port bound by its key, resolved per request); Factory (the replay, built per
//! request from the bindings); Strategy (the clock, the store, the runner).

use std::rc::Rc;

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::{Registrar, RouteRegistry};
use speedyspec_admin_journal::{
    AsOfClock, MemoryFieldSources, Replay, ReplayFactory, ReplayPorts, journal_registrar, system_ms,
};
use speedyspec_admin_journal_contracts::{
    ADMIN_CLOCK, AdminClock, ENTRY_TRANSACTION, EntryTransaction, FIELD_SOURCES, FieldSources,
    JOURNAL_STORE, JournalStore, ROUTE_RUNNER, RouteRunner,
};
use speedyspec_admin_journal_sql::{SqlEntryTransaction, SqlJournalStore};
use speedyspec_admin_rest::{AdminRouteRunner, RestRespond};
use speedyspec_container::Container;
use speedyspec_operation_contracts::{Caller, Identity};
use speedyspec_operation_php::PhpIdentity;
use speedyspec_wp_text_diff::HordeSequenceDiffer;

use crate::database::WorkerDatabase;

/// Binds the journal's ports in `container` and answers the registrar of its routes, over the admin `routes` and
/// `database`.
pub fn journal(
    container: &Rc<Container>,
    routes: Rc<dyn RouteRegistry>,
    database: &WorkerDatabase,
) -> Registrar {
    let clock = Rc::new(AsOfClock::system());
    let admin_clock: Rc<dyn AdminClock> = clock.clone();
    container.singleton_port::<dyn AdminClock>(ADMIN_CLOCK, move |_, _| Ok(admin_clock.clone()));
    container.singleton_port::<dyn FieldSources>(FIELD_SOURCES, |_, _| {
        Ok(Rc::new(MemoryFieldSources::default()))
    });
    let wpdb = database.wpdb.clone();
    container.singleton_port::<dyn JournalStore>(JOURNAL_STORE, move |_, _| {
        Ok(Rc::new(SqlJournalStore::new(wpdb.clone())))
    });
    let wpdb = database.wpdb.clone();
    container.singleton_port::<dyn EntryTransaction>(ENTRY_TRANSACTION, move |_, _| {
        Ok(Rc::new(SqlEntryTransaction::new(wpdb.clone())))
    });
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

/// The replay over the bound ports; `None` while any is unbound (a plugin unbound one).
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
        wall_clock: Rc::new(system_ms),
        differ: Rc::new(HordeSequenceDiffer),
        after_rollback: Rc::new(speedyspec_admin_php::flush_runtime_cache),
        log: Rc::new(speedyspec_admin_php::journal_error_log),
    }))
}

/// The admin routes run in-process as the entry's user, each through the current REST server's pipeline (none
/// outside a request that serves REST: the route answers unavailable).
fn route_runner(routes: Rc<dyn RouteRegistry>) -> AdminRouteRunner {
    let respond: RestRespond = Rc::new(|request, caller: &Caller| {
        let server = speedyspec_rest_php::rest_server().ok()?;
        Some(server.dispatch_batched(request, caller))
    });
    let identity: Rc<dyn Identity> = Rc::new(PhpIdentity::new());
    AdminRouteRunner::new(routes, identity, respond)
}
