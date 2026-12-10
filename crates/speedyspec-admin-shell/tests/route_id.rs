//! `with_route_id`: the route parameter `id` is declared on the operation's input, which stays open.

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_admin_shell::{rest_operation, with_route_id};
use speedyspec_operation_contracts::{Kind, SchemaKind};

struct Nothing;

impl PlainRouteHandler for Nothing {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        unreachable!("the operation is only described")
    }
}

#[test]
fn route_id_is_an_input_and_the_input_stays_open() {
    let operation = with_route_id(rest_operation(
        "ss-admin-api/probe",
        Kind::Command,
        "Probe",
        "A probe.",
        Rc::new(Nothing),
    ));
    let SchemaKind::Object {
        properties,
        additional_properties,
    } = &operation.spec.input.schema.kind
    else {
        panic!("the input is an object");
    };
    assert_eq!(properties.keys().collect::<Vec<_>>(), ["id"]);
    assert!(!properties["id"].required);
    assert!(additional_properties, "the other arguments stay open");
}
