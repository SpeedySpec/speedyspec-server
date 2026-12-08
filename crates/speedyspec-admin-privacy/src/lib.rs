#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! The personal data request routes under `ss-admin-api/v1`, as plain Rust over ports: [`PrivacyPorts`] holds the
//! area contracts (an unbound area is `None` and its route answers as unavailable), the shell's WordPress helpers
//! and hooks ([`ShellHelpers`](speedyspec_admin_shell::ShellHelpers),
//! [`ShellHooks`](speedyspec_admin_shell::ShellHooks)), the write-side ports (`WriteScope`, `PrivacyStep`) and this
//! crate's own small ports ([`PrivacyRequestList`], [`PrivacyHelpers`]).
//!
//! - [`privacy_registrar`] registers the routes of the reference's `WP_REST_Admin_Privacy_Requests_Controller`: Add
//!   (`wp_admin_privacy_add_request()`), the bulk actions (`wp_admin_privacy_bulk_requests()`) and Retry
//!   (`wp_admin_privacy_retry_request()`), plain routes; and the exporter and eraser steps
//!   (`wp_admin_privacy_export_page()`, `wp_admin_privacy_erase_page()`), operations, since they fire the
//!   registration and page filters and call the plugins' callables; [`privacy_operations`] gives those.
//! - The permission check is the controller's (`permissions_check()`): signed in, then the capability of the screen
//!   of the request type, before any id is read; then every id is kept to requests of that type, all or nothing
//!   (`wp_admin_privacy_request_ids()`), before anything changes. An unbound area answers 501 after them.
//!
//! Patterns: Ports and Adapters (every dependency is a port; the PHP adapters live in `speedyspec-admin-php`);
//! Service Locator, optional (the ports are resolved per request by the factory the registrar is given); Transaction
//! Script (one function per reference function: `add_request`, `bulk_requests`, `retry_request`, `export_page`,
//! `erase_page`); Strategy (each bulk action, each step); Notification (a route's refused arguments answered
//! together); Template Method (`WriteScope::run`, the fixed bracket around every write; `PrivacyStep::run`, the Ajax
//! bracket around a step).

mod add;
mod answer;
mod bulk;
mod erase;
mod errors;
mod export;
mod ids;
mod notices;
mod operations;
mod permissions;
mod ports;
mod retry;
mod steps;

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminRoute, PlainRouteHandler, Registrar, RouteHandler, RouteName,
};
use speedyspec_rest_contracts::RestMethod;

pub use notices::PrivacyNotice;
pub use operations::{
    PRIVACY_ERASE, PRIVACY_EXPORT, PRIVACY_REQUESTS_BULK, PRIVACY_REQUESTS_CREATE,
    PRIVACY_REQUESTS_RETRY, privacy_operations,
};
pub use ports::{
    PhpAnswer, PrivacyHelpers, PrivacyPorts, PrivacyRequestList, RegisteredCallback, Registration,
};
pub use steps::StepAnswer;

pub(crate) use speedyspec_admin_shell::area::{param, route_id};

/// Builds the ports for one call (they are resolved per request: what is bound can change between requests).
pub type PrivacyPortsFactory = Rc<dyn Fn() -> PrivacyPorts>;

/// The request types a screen's `type` names (the routes' `enum`).
pub(crate) const REQUEST_TYPES: [&str; 2] = ["export_personal_data", "remove_personal_data"];

/// The privacy routes, registered at the start of every request.
pub fn privacy_registrar(ports: PrivacyPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        let plain = |name: &str, route: &str, handler: Rc<dyn PlainRouteHandler>| AdminRoute {
            name: RouteName::new(name).expect("the privacy route names are valid"),
            route: route.to_owned(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Plain(handler),
            capability: None,
            hooks: Vec::new(),
        };
        let operation = |name: &str, route: &str, hooks: &[&str]| AdminRoute {
            name: RouteName::new(name).expect("the privacy route names are valid"),
            route: route.to_owned(),
            methods: vec![RestMethod::Post],
            handler: RouteHandler::Operation(name.into()),
            capability: None,
            hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
        };
        for route in [
            plain(
                PRIVACY_REQUESTS_CREATE,
                "/privacy/requests",
                Rc::new(add::AddRequest {
                    ports: ports.clone(),
                }),
            ),
            plain(
                PRIVACY_REQUESTS_BULK,
                "/privacy/requests/bulk",
                Rc::new(bulk::BulkRequests {
                    ports: ports.clone(),
                }),
            ),
            plain(
                PRIVACY_REQUESTS_RETRY,
                "/privacy/requests/(?P<id>[\\d]+)/retry",
                Rc::new(retry::RetryRequest {
                    ports: ports.clone(),
                }),
            ),
            operation(
                PRIVACY_EXPORT,
                "/privacy/requests/(?P<id>[\\d]+)/export",
                &operations::EXPORT_HOOKS,
            ),
            operation(
                PRIVACY_ERASE,
                "/privacy/requests/(?P<id>[\\d]+)/erase",
                &operations::ERASE_HOOKS,
            ),
        ] {
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}
