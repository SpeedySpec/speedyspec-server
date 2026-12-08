//! The admin's operation routes bound as operation handlers: the composition root is where the admin seam meets the
//! operation dispatcher, so the adapter between them lives here, not in either seam.
//!
//! Patterns: Adapter ([`AdminOperationRoute`] to the dispatcher's [`OperationHandler`]).

use std::any::Any;
use std::rc::Rc;

use speedyspec_admin_contracts::RouteName;
use speedyspec_admin_rest::{AdminOperationHandler, AdminOperationRoute};
use speedyspec_container::Container;
use speedyspec_operation_contracts::{Caller, Category, OperationError, Value};
use speedyspec_operation_dispatch::{OperationHandler, bind_handler};

/// An admin operation route as the dispatcher's handler: neutral, answered from the REST request being dispatched.
struct DispatchedAdminRoute(AdminOperationRoute);

impl OperationHandler for DispatchedAdminRoute {
    fn handle(&self, _: Box<dyn Any>, _: &Caller) -> Result<Box<dyn Any>, OperationError> {
        Err(OperationError::new(
            "handler_not_neutral",
            Category::Internal,
            "an admin operation route takes neutral values",
        ))
    }

    fn neutral(&self) -> bool {
        true
    }

    fn handle_neutral(&self, _: &Value, caller: &Caller) -> Result<Value, OperationError> {
        self.0.answer(caller)
    }
}

/// Binds `handler` as the handler of the admin operation `operation`: the operation dispatcher runs it, inside a REST
/// dispatch, with the `AdminCall` built from the request (headers and raw body included).
pub(crate) fn bind_admin_operation(
    container: &Container,
    operation: &str,
    route: RouteName,
    handler: Rc<dyn AdminOperationHandler>,
) {
    let route: Rc<dyn OperationHandler> = Rc::new(DispatchedAdminRoute(AdminOperationRoute::new(
        route,
        handler,
        Rc::new(speedyspec_rest::DispatchStack),
    )));
    bind_handler(container, operation, move |_, _| Ok(route.clone()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply};
    use speedyspec_operation_contracts::Identity;
    use speedyspec_operation_dispatch::handler_key;

    struct Nobody;
    impl Identity for Nobody {
        fn can(&self, _: Option<u64>, _: &str, _: &[Value]) -> bool {
            false
        }
    }

    struct Never;
    impl AdminOperationHandler for Never {
        fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
            panic!("no request is being dispatched");
        }
    }

    #[test]
    fn binds_a_neutral_handler_that_answers_from_the_rest_request() {
        let container = Container::new();
        bind_admin_operation(
            &container,
            "ss-admin-api/settings-update",
            RouteName::new("ss-admin-api/settings-update").unwrap(),
            Rc::new(Never),
        );
        let handler = container
            .make_port::<dyn OperationHandler>(&handler_key("ss-admin-api/settings-update"))
            .expect("bound");
        assert!(handler.neutral());
        let caller = Caller::new(None, "rest", Rc::new(Nobody));
        let error = handler
            .handle_neutral(&Value::Null, &caller)
            .expect_err("outside a REST dispatch");
        assert_eq!(error.code, "ss_admin_no_request");
        let typed = handler
            .handle(Box::new(()), &caller)
            .expect_err("value objects refused");
        assert_eq!(typed.code, "handler_not_neutral");
    }

    #[test]
    fn binds_every_settings_operation_as_a_neutral_handler() {
        let container = Container::new();
        let ports: speedyspec_admin_settings::SettingsPortsFactory =
            Rc::new(|| -> speedyspec_admin_settings::SettingsPorts {
                panic!("no settings route runs while binding")
            });
        let operations = speedyspec_admin_settings::settings_operations(ports);
        assert!(
            operations
                .iter()
                .any(|o| o.spec.name.as_str() == "ss-admin-api/settings-general-update"),
            "the general screen's save is an operation"
        );
        let names: Vec<String> = operations
            .iter()
            .map(|o| o.spec.name.as_str().to_owned())
            .collect();
        for operation in operations {
            bind_admin_operation(
                &container,
                operation.spec.name.as_str(),
                operation.route,
                Rc::new(speedyspec_admin_rest::PlainAsOperation(operation.handler)),
            );
        }
        let caller = Caller::new(None, "rest", Rc::new(Nobody));
        for name in names {
            let handler = container
                .make_port::<dyn OperationHandler>(&handler_key(&name))
                .unwrap_or_else(|_| panic!("{name} is bound"));
            assert!(handler.neutral(), "{name}");
            let error = handler
                .handle_neutral(&Value::Null, &caller)
                .expect_err("outside a REST dispatch");
            assert_eq!(error.code, "ss_admin_no_request", "{name}");
        }
    }
}
