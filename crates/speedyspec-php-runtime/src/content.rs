//! The admin's content routes mounted in the worker: each content area's registrar added to the admin area and each
//! of its operations bound as the shell's are (`worker.rs`), over one [`ContentPortsFactory`].
//!
//! Patterns: Composition Root (the areas are wired here, not in their crates); Factory Method ([`ports`]: the content
//! ports per request); Adapter (each plain handler wrapped in `PlainAsOperation`, as the shell's).

use std::rc::Rc;

use speedyspec_admin_content::{ContentOperation, ContentPortsFactory};
use speedyspec_admin_contracts::Registrar;
use speedyspec_admin_php::AdminArea;
use speedyspec_container::Container;
use speedyspec_operation_contracts::OperationSpec;

use crate::database::WorkerDatabase;

/// One content area: its registrar and its operations, each built over the content ports.
type Area = (
    fn(ContentPortsFactory) -> Registrar,
    fn(ContentPortsFactory) -> Vec<ContentOperation>,
);

/// The content areas the worker serves. Each area adds its own line: `(<area>_registrar, <area>_operations)`.
const AREAS: &[Area] = &[
    (
        speedyspec_admin_posts::posts_registrar,
        speedyspec_admin_posts::posts_operations,
    ),
    (
        speedyspec_admin_media::media_registrar,
        speedyspec_admin_media::media_operations,
    ),
    (
        speedyspec_admin_terms::terms_registrar,
        speedyspec_admin_terms::terms_operations,
    ),
    (
        speedyspec_admin_comments::comments_registrar,
        speedyspec_admin_comments::comments_operations,
    ),
    (
        speedyspec_admin_links::links_registrar,
        speedyspec_admin_links::links_operations,
    ),
    (
        speedyspec_admin_dashboard::dashboard_registrar,
        speedyspec_admin_dashboard::dashboard_operations,
    ),
];

/// Mounts every content area: adds its registrar to `admin`, binds each of its operations in `container` and adds the
/// operation's contract to `operations`, as `worker.rs` does for the shell.
pub(crate) fn register(
    admin: &AdminArea,
    ports: ContentPortsFactory,
    operations: &mut Vec<OperationSpec>,
    container: &Container,
) {
    mount(AREAS, admin, ports, operations, container);
}

fn mount(
    areas: &[Area],
    admin: &AdminArea,
    ports: ContentPortsFactory,
    operations: &mut Vec<OperationSpec>,
    container: &Container,
) {
    for (registrar, area_operations) in areas {
        admin.add_registrar(registrar(ports.clone()));
        for operation in area_operations(ports.clone()) {
            crate::admin_operations::bind_admin_operation(
                container,
                operation.spec.name.as_str(),
                operation.route,
                Rc::new(speedyspec_admin_rest::PlainAsOperation(operation.handler)),
            );
            operations.push(operation.spec);
        }
    }
}

/// The content ports for each request, over the same identity, options and metadata as the shell's: the users key's
/// identity, else `user_can()` through PHP; the native database's options and metadata, else WordPress's own
/// functions.
pub(crate) fn ports(
    admin: &AdminArea,
    database: Option<&WorkerDatabase>,
    container: &Rc<Container>,
) -> ContentPortsFactory {
    let options: Rc<dyn speedyspec_wp_options_contracts::Options> = match database {
        Some(database) => database.options.clone(),
        None => Rc::new(speedyspec_admin_php::PhpOptions),
    };
    let meta: Rc<dyn speedyspec_wp_meta_contracts::Metadata> = match database {
        Some(database) => database.meta.clone(),
        None => Rc::new(speedyspec_admin_php::PhpMetadata),
    };
    let identity: Rc<dyn speedyspec_operation_contracts::Identity> =
        Rc::new(speedyspec_wp_users_php::IdentityProxy::new(
            container,
            Rc::new(speedyspec_operation_php::PhpIdentity::new()),
        ));
    let admin = admin.clone();
    Rc::new(move || admin.content_ports(identity.clone(), options.clone(), meta.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
    use speedyspec_operation_contracts::Kind;
    use speedyspec_operation_dispatch::{OperationHandler, handler_key};

    fn admin(container: &Rc<Container>) -> AdminArea {
        AdminArea::new(
            container.clone(),
            Rc::new(speedyspec_rest_php::rest_request_object),
        )
    }

    /// Ports no test builds: mounting only hands the factory on.
    fn unbuilt() -> ContentPortsFactory {
        Rc::new(|| unreachable!("mounting builds no ports"))
    }

    struct Never;
    impl PlainRouteHandler for Never {
        fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
            unreachable!("no request is dispatched")
        }
    }

    fn sample_registrar(_: ContentPortsFactory) -> Registrar {
        Rc::new(|_, _| {})
    }

    fn sample_operations(_: ContentPortsFactory) -> Vec<ContentOperation> {
        vec![speedyspec_admin_content::operation(
            "ss-admin-api/sample-content",
            Kind::Command,
            "Sample",
            "A content operation for the wiring test.",
            &["id"],
            Rc::new(Never),
        )]
    }

    #[test]
    fn mount_binds_each_operation() {
        let container = Rc::new(Container::new());
        let admin = admin(&container);
        let mut operations = Vec::new();
        mount(
            &[(sample_registrar, sample_operations)],
            &admin,
            unbuilt(),
            &mut operations,
            &container,
        );
        let names: Vec<&str> = operations.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["ss-admin-api/sample-content"]);
        let handler = container
            .make_port::<dyn OperationHandler>(&handler_key("ss-admin-api/sample-content"))
            .expect("the operation's handler is bound");
        assert!(handler.neutral(), "bound as the shell's: a neutral route");
    }

    #[test]
    fn register_binds_exactly_the_areas_operations() {
        let container = Rc::new(Container::new());
        let admin = admin(&container);
        let mut operations = Vec::new();
        register(&admin, unbuilt(), &mut operations, &container);
        let expected: Vec<String> = AREAS
            .iter()
            .flat_map(|(_, area)| area(unbuilt()))
            .map(|o| o.spec.name.as_str().to_owned())
            .collect();
        let bound: Vec<String> = operations
            .iter()
            .map(|s| s.name.as_str().to_owned())
            .collect();
        assert_eq!(bound, expected);
        for name in &bound {
            assert!(
                container
                    .make_port::<dyn OperationHandler>(&handler_key(name))
                    .is_ok(),
                "{name} unbound"
            );
        }
    }
}
