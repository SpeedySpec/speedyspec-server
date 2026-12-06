//! The users routes' operations: their contracts, for the REST transport to register, and their handlers, for the
//! runtime to bind, built as the shell's are ([`ShellOperation`], `speedyspec_admin_shell::rest_operation`). A route is an operation when the route itself fires a hook
//! (Ruling R2: `enable_edit_any_user_configuration` in the permission checks makes one). Each declares only the
//! `rest` transport and checks its own permission as its reference does.
//!
//! The input schema is an open object: the handler reads and checks the request's parameters itself, so a refused
//! argument answers WordPress's error, not the operation API's.

use std::rc::Rc;

use speedyspec_admin_shell::{ShellOperation, rest_operation as operation};
use speedyspec_operation_contracts::{Kind, Schema, SchemaKind};

use crate::UsersPortsFactory;
use crate::application_passwords::ApplicationPasswordRows;
use crate::bulk::UsersBulk;
use crate::create_user::UsersCreate;
use crate::email_change::EmailChangeDismiss;
use crate::existing::AddExisting;
use crate::password_reset::PasswordResetSend;
use crate::sessions::SessionsDestroy;
use crate::suggest::SuggestUsers;
use crate::update_user::UsersUpdate;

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

/// An operation whose route carries an `id`: its input is open (`Any`), so the REST transport accepts the route
/// parameter as an input, as it does for legacy routes (the handler reads and checks `id` itself).
fn with_route_id(mut operation: ShellOperation) -> ShellOperation {
    operation.spec.input.schema = Schema::of(SchemaKind::Any);
    operation
}

/// The users routes' operations, answering through the ports `ports` builds.
pub fn users_operations(ports: UsersPortsFactory) -> Vec<ShellOperation> {
    vec![
        operation(
            USERS_CREATE,
            Kind::Command,
            "Add a user",
            "Adds a user from the Add User form, or on a network signs them up.",
            Rc::new(UsersCreate {
                ports: ports.clone(),
            }),
        ),
        operation(
            USERS_BULK,
            Kind::Command,
            "Users bulk action",
            "Runs a bulk action of the Users list: change the role, send password reset links, delete or remove, or a plugin's.",
            Rc::new(UsersBulk {
                ports: ports.clone(),
            }),
        ),
        operation(
            USERS_ADD_EXISTING,
            Kind::Command,
            "Add an existing user",
            "Adds an existing user of the network to this site, or invites them.",
            Rc::new(AddExisting {
                ports: ports.clone(),
            }),
        ),
        operation(
            USERS_SUGGEST,
            Kind::Query,
            "Suggest users",
            "The users the Add Existing User field suggests.",
            Rc::new(SuggestUsers {
                ports: ports.clone(),
            }),
        ),
        with_route_id(operation(
            USERS_UPDATE,
            Kind::Command,
            "Save a profile",
            "Saves the Profile or Edit User form.",
            Rc::new(UsersUpdate {
                ports: ports.clone(),
            }),
        )),
        with_route_id(operation(
            USERS_SESSIONS_DESTROY,
            Kind::Command,
            "Log a user out",
            "Logs a user out everywhere, or oneself everywhere else.",
            Rc::new(SessionsDestroy {
                ports: ports.clone(),
            }),
        )),
        with_route_id(operation(
            USERS_PASSWORD_RESET,
            Kind::Command,
            "Send a password reset link",
            "Emails a user a link to reset their password.",
            Rc::new(PasswordResetSend {
                ports: ports.clone(),
            }),
        )),
        with_route_id(operation(
            USERS_APPLICATION_PASSWORDS,
            Kind::Query,
            "Application password rows",
            "A user's application passwords, as the Profile and Edit User form lists them.",
            Rc::new(ApplicationPasswordRows {
                ports: ports.clone(),
            }),
        )),
        operation(
            USERS_EMAIL_CHANGE_DISMISS,
            Kind::Command,
            "Cancel an email change",
            "Cancels the signed-in user's pending email change.",
            Rc::new(EmailChangeDismiss { ports }),
        ),
    ]
}
