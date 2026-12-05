//! The content areas' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind. The shape is the shell's (`speedyspec-admin-shell`'s private `operation()`), with the route's
//! path parameters declared on the input, or the binding would not expose them.

use std::any::Any;
use std::collections::BTreeSet;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{PlainRouteHandler, RouteName};
use speedyspec_operation_contracts::{
    Caller, Category, ContractMapper, ContractSpec, Kind, Labels, OperationError, OperationName,
    OperationSpec, PermissionCheck, Property, Schema, SchemaKind, Value,
};

/// The transport the content operations are served on.
const REST: &str = "rest";

/// One content operation: its contract, its route's name and its handler.
pub struct ContentOperation {
    pub spec: OperationSpec,
    pub route: RouteName,
    pub handler: Rc<dyn PlainRouteHandler>,
}

/// An operation as the shell builds its own: an open input (the handler reads and checks the request itself, so a
/// refused argument answers WordPress's error) with `path_params` declared (`Any`, not required), any output, the
/// neutral mapper, idempotent for a query, served on `rest` only, and open to everyone (the handler checks who may,
/// as its reference's permission callback does).
pub fn operation(
    name: &str,
    kind: Kind,
    title: &str,
    description: &str,
    path_params: &[&str],
    handler: Rc<dyn PlainRouteHandler>,
) -> ContentOperation {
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
    ContentOperation {
        spec: OperationSpec {
            name: OperationName::parse(name).expect("the content operation names are valid"),
            kind,
            resource: None,
            idempotent: kind == Kind::Query,
            destructive: false,
            pagination: None,
            input: ContractSpec {
                schema: Schema::of(SchemaKind::Object {
                    properties,
                    additional_properties: true,
                }),
                mapper: Rc::new(Neutral),
            },
            output: ContractSpec {
                schema: Schema::of(SchemaKind::Any),
                mapper: Rc::new(Neutral),
            },
            errors: Vec::new(),
            labels: Labels {
                title: title.to_owned(),
                description: description.to_owned(),
            },
            deprecated: None,
            transports: Some(BTreeSet::from([REST.to_owned()])),
            permission: Rc::new(Everyone),
        },
        route: route_name(name),
        handler,
    }
}

/// `name` as a route name (`ss-admin-api/<lowercase-dashed>`).
pub fn route_name(name: &str) -> RouteName {
    RouteName::new(name).expect("the content route names are valid")
}

/// The neutral value as its own value object: the handler reads the request, not a typed input.
struct Neutral;

impl ContractMapper for Neutral {
    fn type_name(&self) -> &str {
        "Value"
    }

    fn hydrate(&self, value: &Value) -> Result<Box<dyn Any>, OperationError> {
        Ok(Box::new(value.clone()))
    }

    fn extract(&self, object: &dyn Any) -> Result<Value, OperationError> {
        object.downcast_ref::<Value>().cloned().ok_or_else(|| {
            OperationError::new(
                "invalid_output",
                Category::Internal,
                "the output is not a neutral value",
            )
        })
    }
}

/// Everyone may call: the handler checks who may, as its reference's permission callback does.
struct Everyone;

impl PermissionCheck for Everyone {
    fn check(&self, _: &Caller, _: &dyn Any) -> Result<(), OperationError> {
        Ok(())
    }
}
