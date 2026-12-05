//! The users routes' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind, as the shell's ([`ShellOperation`]). A route is an operation when the route itself fires a hook
//! (Ruling R2: `enable_edit_any_user_configuration` in the permission checks makes one). Each declares only the
//! `rest` transport and checks its own permission as its reference does.
//!
//! The input schema is an open object: the handler reads and checks the request's parameters itself, so a refused
//! argument answers WordPress's error, not the operation API's.

use std::any::Any;
use std::collections::BTreeSet;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler, RouteName};
use speedyspec_admin_shell::ShellOperation;
use speedyspec_operation_contracts::{
    Caller, Category, ContractMapper, ContractSpec, Kind, Labels, OperationError, OperationName,
    OperationSpec, PermissionCheck, Schema, SchemaKind, Value,
};

use crate::UsersPortsFactory;
use crate::email_change::EmailChangeDismiss;

/// The Add User form (`POST users`).
pub const USERS_CREATE: &str = "ss-admin-api/users-create";
/// The Users list's bulk actions (`POST users/bulk`).
pub const USERS_BULK: &str = "ss-admin-api/users-bulk";
/// The Add Existing User form (`POST users/existing`).
pub const USERS_ADD_EXISTING: &str = "ss-admin-api/users-add-existing";
/// The users Add Existing User suggests (`GET users/suggest`).
pub const USERS_SUGGEST: &str = "ss-admin-api/users-suggest";
/// The Profile and Edit User form (`POST users/{id}`).
pub const USERS_UPDATE: &str = "ss-admin-api/users-update";
/// Log Out Everywhere (Else) (`DELETE users/{id}/sessions`).
pub const USERS_SESSIONS_DESTROY: &str = "ss-admin-api/users-sessions-destroy";
/// Send Reset Link (`POST users/{id}/password-reset`).
pub const USERS_PASSWORD_RESET: &str = "ss-admin-api/users-password-reset";
/// A user's application password rows (`GET users/{id}/application-passwords`).
pub const USERS_APPLICATION_PASSWORDS: &str = "ss-admin-api/users-application-passwords";
/// Cancelling a pending email change (`DELETE users/me/email-change`).
pub const USERS_EMAIL_CHANGE_DISMISS: &str = "ss-admin-api/users-email-change-dismiss";

/// The transport the users operations are served on.
const REST: &str = "rest";

/// The users routes' operations, answering through the ports `ports` builds.
pub fn users_operations(ports: UsersPortsFactory) -> Vec<ShellOperation> {
    vec![
        operation(
            USERS_CREATE,
            Kind::Command,
            "Add a user",
            "Adds a user from the Add User form, or on a network signs them up.",
            Rc::new(Pending),
        ),
        operation(
            USERS_BULK,
            Kind::Command,
            "Users bulk action",
            "Runs a bulk action of the Users list: change the role, send password reset links, delete or remove, or a plugin's.",
            Rc::new(Pending),
        ),
        operation(
            USERS_ADD_EXISTING,
            Kind::Command,
            "Add an existing user",
            "Adds an existing user of the network to this site, or invites them.",
            Rc::new(Pending),
        ),
        operation(
            USERS_SUGGEST,
            Kind::Query,
            "Suggest users",
            "The users the Add Existing User field suggests.",
            Rc::new(Pending),
        ),
        operation(
            USERS_UPDATE,
            Kind::Command,
            "Save a profile",
            "Saves the Profile or Edit User form.",
            Rc::new(Pending),
        ),
        operation(
            USERS_SESSIONS_DESTROY,
            Kind::Command,
            "Log a user out",
            "Logs a user out everywhere, or oneself everywhere else.",
            Rc::new(Pending),
        ),
        operation(
            USERS_PASSWORD_RESET,
            Kind::Command,
            "Send a password reset link",
            "Emails a user a link to reset their password.",
            Rc::new(Pending),
        ),
        operation(
            USERS_APPLICATION_PASSWORDS,
            Kind::Query,
            "Application password rows",
            "A user's application passwords, as the Profile and Edit User form lists them.",
            Rc::new(Pending),
        ),
        operation(
            USERS_EMAIL_CHANGE_DISMISS,
            Kind::Command,
            "Cancel an email change",
            "Cancels the signed-in user's pending email change.",
            Rc::new(EmailChangeDismiss { ports }),
        ),
    ]
}

/// A route whose port has not landed yet: 501 `ss_admin_unavailable`, area `users`.
pub(crate) struct Pending;

impl PlainRouteHandler for Pending {
    fn handle(&self, _: &AdminCall) -> Result<AdminReply, AdminError> {
        Err(AdminError::Unavailable {
            area: "users".to_owned(),
        })
    }
}

fn operation(
    name: &str,
    kind: Kind,
    title: &str,
    description: &str,
    handler: Rc<dyn PlainRouteHandler>,
) -> ShellOperation {
    let open = || ContractSpec {
        schema: Schema::of(SchemaKind::Object {
            properties: IndexMap::new(),
            additional_properties: true,
        }),
        mapper: Rc::new(Neutral),
    };
    ShellOperation {
        spec: OperationSpec {
            name: OperationName::parse(name).expect("the users operation names are valid"),
            kind,
            resource: None,
            idempotent: kind == Kind::Query,
            destructive: false,
            pagination: None,
            input: open(),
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
        route: RouteName::new(name).expect("the users route names are valid"),
        handler,
    }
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
