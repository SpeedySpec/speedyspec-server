//! The privacy routes' names, and their operations for the runtime to bind. Add, the bulk actions and Retry are
//! plain routes: they fire no hook themselves (the hooks fire inside the privacy and posts contracts). The exporter
//! and eraser steps, which fire the registration filters and the plugins' callables, are the operations
//! (`ss-admin-api/privacy-export`, `ss-admin-api/privacy-erase`).

use std::rc::Rc;

use speedyspec_admin_shell::{ShellOperation, rest_operation as operation};
use speedyspec_operation_contracts::{Kind, Schema, SchemaKind};

use crate::PrivacyPortsFactory;
use crate::steps::{Step, StepRoute};

/// Add, as the screen's form (`POST privacy/requests`).
pub const PRIVACY_REQUESTS_CREATE: &str = "ss-admin-api/privacy-requests-create";
/// The request lists' bulk actions (`POST privacy/requests/bulk`).
pub const PRIVACY_REQUESTS_BULK: &str = "ss-admin-api/privacy-requests-bulk";
/// A failed request's Retry (`POST privacy/requests/{id}/retry`).
pub const PRIVACY_REQUESTS_RETRY: &str = "ss-admin-api/privacy-requests-retry";

/// One page of an exporter (`POST privacy/requests/{id}/export`).
pub const PRIVACY_EXPORT: &str = "ss-admin-api/privacy-export";
/// One page of an eraser (`POST privacy/requests/{id}/erase`).
pub const PRIVACY_ERASE: &str = "ss-admin-api/privacy-erase";

/// The hooks the export step fires: the registration filter (whose exporters' callables it calls) and the page
/// filter.
pub(crate) const EXPORT_HOOKS: [&str; 2] = [crate::export::EXPORTERS, crate::export::EXPORT_PAGE];
/// The hooks the erase step fires.
pub(crate) const ERASE_HOOKS: [&str; 2] = [crate::erase::ERASERS, crate::erase::ERASURE_PAGE];

/// An operation whose route carries an `id`: its input is open (`Any`), so the REST transport accepts the route
/// parameter as an input, as it does for legacy routes (the handler reads and checks `id` itself).
fn with_route_id(mut operation: ShellOperation) -> ShellOperation {
    operation.spec.input.schema = Schema::of(SchemaKind::Any);
    operation
}

/// The privacy routes' operations, answering through the ports `ports` builds: the exporter and eraser steps.
pub fn privacy_operations(ports: PrivacyPortsFactory) -> Vec<ShellOperation> {
    vec![
        with_route_id(operation(
            PRIVACY_EXPORT,
            Kind::Command,
            "Export personal data",
            "Runs one page of a personal data exporter for an export request, as the Export Personal Data screen does.",
            Rc::new(StepRoute {
                ports: ports.clone(),
                step: Step::Export,
            }),
        )),
        with_route_id(operation(
            PRIVACY_ERASE,
            Kind::Command,
            "Erase personal data",
            "Runs one page of a personal data eraser for an erasure request, as the Erase Personal Data screen does.",
            Rc::new(StepRoute {
                ports,
                step: Step::Erase,
            }),
        )),
    ]
}
