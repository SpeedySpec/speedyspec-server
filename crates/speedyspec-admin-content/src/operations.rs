//! The content areas' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind. The shape is the shell's (`speedyspec_admin_shell::rest_operation`), with the route's path
//! parameters declared on the input, or the binding would not expose them.

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{PlainRouteHandler, RouteName};
use speedyspec_admin_shell::rest_operation;
use speedyspec_operation_contracts::{Kind, OperationSpec, Property, Schema, SchemaKind};

/// One content operation: its contract, its route's name and its handler.
pub struct ContentOperation {
    pub spec: OperationSpec,
    pub route: RouteName,
    pub handler: Rc<dyn PlainRouteHandler>,
}

/// An operation as the shell builds its own ([`rest_operation`]: an open input, any output, the neutral mapper,
/// idempotent for a query, served on `rest` only, open to everyone), with `path_params` declared on the input (`Any`,
/// not required), or the REST transport would refuse a binding whose route parameter is not an input. The handler
/// checks who may, as its reference's permission callback does.
pub fn operation(
    name: &str,
    kind: Kind,
    title: &str,
    description: &str,
    path_params: &[&str],
    handler: Rc<dyn PlainRouteHandler>,
) -> ContentOperation {
    let mut shell = rest_operation(name, kind, title, description, handler);
    let properties: IndexMap<String, Property> = path_params
        .iter()
        .map(|param| {
            (
                (*param).to_owned(),
                Property {
                    schema: Schema::of(SchemaKind::Any),
                    required: false,
                },
            )
        })
        .collect();
    shell.spec.input.schema = Schema::of(SchemaKind::Object {
        properties,
        additional_properties: true,
    });
    ContentOperation {
        spec: shell.spec,
        route: shell.route,
        handler: shell.handler,
    }
}

/// `name` as a route name (`ss-admin-api/<lowercase-dashed>`).
pub fn route_name(name: &str) -> RouteName {
    RouteName::new(name).expect("the content route names are valid")
}
