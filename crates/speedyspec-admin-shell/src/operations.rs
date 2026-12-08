//! The shell's operations: their contracts, for the REST transport to register, and their handlers, for the runtime
//! to bind (the PHP runtime's `bind_admin_operation`, over `speedyspec_admin_rest::AdminOperationRoute`). Each takes
//! the [`AdminCall`] built from the request (P1), declares only the `rest` transport (P3), and checks its own
//! permission as its reference does.
//!
//! The input schema is an open object: the handler reads and checks the request's parameters itself, so a refused
//! argument answers WordPress's error, not the operation API's.
//!
//! [`AdminCall`]: speedyspec_admin_contracts::AdminCall

use std::any::Any;
use std::collections::BTreeSet;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{PlainRouteHandler, RouteName};
use speedyspec_operation_contracts::{
    Caller, Category, ContractMapper, ContractSpec, Kind, Labels, OperationError, OperationName,
    OperationSpec, PermissionCheck, Property, Schema, SchemaKind, Value,
};

use crate::PortsFactory;
use crate::admin_email::AdminEmail;
use crate::notices::Notices;
use crate::router::Router;
use crate::screen_assets::ScreenAssets;
use crate::screen_preferences::ScreenPreferences;
use crate::screens::post::ScreensPost;
use crate::screens::render::ScreensRender;
use crate::sign_on::SessionCreate;

/// The router manifest (`GET router`).
pub const ROUTER: &str = "ss-admin-api/router";
/// Signing in (`POST session`).
pub const SESSION_CREATE: &str = "ss-admin-api/session-create";
/// Answering the administration email verification (`POST session/admin-email`).
pub const SESSION_ADMIN_EMAIL: &str = "ss-admin-api/session-admin-email";
/// A native page's classic admin notices (`GET notices`).
pub const NOTICES: &str = "ss-admin-api/notices";
/// The scripts and styles a native page's classic screen queues (`GET screen-assets`).
pub const SCREEN_ASSETS: &str = "ss-admin-api/screen-assets";

/// Saving a screen's layout preferences (`POST screen-preferences/{screen}`).
pub const SCREEN_PREFERENCES: &str = "ss-admin-api/screen-preferences";

/// A classic plugin page, rendered as `wp-admin/admin.php?page={page}` renders it (`GET screens/{page}`).
pub const SCREENS_RENDER: &str = "ss-admin-api/screens-render";

/// A form a classic plugin page printed, posted to the page, `options.php` or `admin-post.php`
/// (`POST screens/{page}`).
pub const SCREENS_POST: &str = "ss-admin-api/screens-post";

/// The transport the shell's operations are served on.
const REST: &str = "rest";

/// One shell operation: its contract, its route's name and its handler.
pub struct ShellOperation {
    pub spec: OperationSpec,
    pub route: RouteName,
    pub handler: Rc<dyn PlainRouteHandler>,
}

/// The shell's operations, answering through the ports `ports` builds.
pub fn shell_operations(ports: PortsFactory) -> Vec<ShellOperation> {
    vec![
        admin_operation(
            ROUTER,
            Kind::Query,
            "Admin router",
            "The admin menu, the script modules, component replacements and slots, and the requested page.",
            Rc::new(Router {
                ports: ports.clone(),
            }),
        ),
        admin_operation(
            SESSION_CREATE,
            Kind::Command,
            "Sign in",
            "Signs a user in to the admin and starts their session.",
            Rc::new(SessionCreate {
                ports: ports.clone(),
            }),
        ),
        admin_operation(
            SESSION_ADMIN_EMAIL,
            Kind::Command,
            "Answer the administration email verification",
            "Confirms the administration email, or asks to be reminded later.",
            Rc::new(AdminEmail {
                ports: ports.clone(),
            }),
        ),
        page_args(admin_operation(
            NOTICES,
            Kind::Query,
            "Admin notices",
            "What the classic admin notice callbacks of a native page print, and the scripts and styles they queue.",
            Rc::new(Notices {
                ports: ports.clone(),
            }),
        )),
        page_args(admin_operation(
            SCREEN_ASSETS,
            Kind::Query,
            "Admin screen assets",
            "The scripts and styles a native page's classic screen queues on admin_enqueue_scripts.",
            Rc::new(ScreenAssets {
                ports: ports.clone(),
            }),
        )),
        screen_args(admin_operation(
            SCREEN_PREFERENCES,
            Kind::Command,
            "Save screen preferences",
            "Saves a screen's layout preferences: its boxes, columns, items per page and list mode.",
            Rc::new(ScreenPreferences {
                ports: ports.clone(),
            }),
        )),
        plugin_page_args(admin_operation(
            SCREENS_RENDER,
            Kind::Query,
            "Plugin screen",
            "A classic plugin page as admin.php renders it: its title, head, notices, body and footer, and the scripts and styles it queues.",
            Rc::new(ScreensRender {
                ports: ports.clone(),
            }),
        )),
        screen_post_args(admin_operation(
            SCREENS_POST,
            Kind::Command,
            "Plugin screen form",
            "Posts a form a classic plugin page printed: to the page itself, to options.php (the Settings API) or to admin-post.php.",
            Rc::new(ScreensPost { ports }),
        )),
    ]
}

/// One admin operation named `name` (a valid route name, `ss-admin-api/<name>`): an open input schema (the handler
/// reads and checks the request itself), any output, the `rest` transport only, and [`Everyone`] as its permission
/// (the handler checks who may, as its reference's permission callback does). The admin's route and area crates build
/// their operations with it (it is exported as `admin_operation` and as `rest_operation`).
///
/// Panics when `name` is not a valid operation and route name.
pub fn admin_operation(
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
            name: OperationName::parse(name).expect("admin operation names are valid"),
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
        route: RouteName::new(name).expect("admin route names are valid"),
        handler,
    }
}

/// Declares a page route's arguments on its input: `path` (string, default `""`: the page relative to its admin area,
/// with its query string) and `context` (`site`, `network` or `user`, default `site`). They are declared, not
/// constrained (`Any`): the handler checks them as `WP_REST_Request::has_valid_params()` does, so a refused argument
/// answers WordPress's own `rest_invalid_param` details, not the validator's.
fn page_args(mut operation: ShellOperation) -> ShellOperation {
    let argument = |description: &str| Property {
        schema: Schema {
            description: Some(description.to_owned()),
            ..Schema::of(SchemaKind::Any)
        },
        required: false,
    };
    operation.spec.input.schema = Schema::of(SchemaKind::Object {
        properties: IndexMap::from([
            (
                "path".to_owned(),
                argument(concat!(
                    "Path of the page, relative to its admin area, including its query string ",
                    "(a string; default \"\").",
                )),
            ),
            (
                "context".to_owned(),
                argument("Admin context of the page: site, network or user (default site)."),
            ),
        ]),
        additional_properties: true,
    });
    operation
}

/// Declares the route parameter `id` (the id of the user or request the route names; the route always has it) on an
/// operation's input, which stays an open object. Declared, not constrained (`Any`, not required): the REST transport
/// refuses a binding whose route parameter is not an input, and the handler checks `id` itself, as
/// `WP_REST_Request::has_valid_params()` does. For the area crates' operations whose route has an `{id}`.
pub fn with_route_id(mut operation: ShellOperation) -> ShellOperation {
    operation.spec.input.schema = Schema::of(SchemaKind::Object {
        properties: IndexMap::from([(
            "id".to_owned(),
            Property {
                schema: Schema {
                    description: Some("The id the route names.".to_owned()),
                    ..Schema::of(SchemaKind::Any)
                },
                required: false,
            },
        )]),
        additional_properties: true,
    });
    operation
}

/// Declares the screen preferences' route parameter, `screen` (the screen ID, as `sanitize_key()` leaves it; the route
/// always has it), and `referer` (string, default `""`), on its input. Declared, not constrained (`Any`, not required):
/// the handler checks every argument as `WP_REST_Request::has_valid_params()` does, so a refused one answers
/// WordPress's own details.
fn screen_args(mut operation: ShellOperation) -> ShellOperation {
    let argument = |description: &str| Property {
        schema: Schema {
            description: Some(description.to_owned()),
            ..Schema::of(SchemaKind::Any)
        },
        required: false,
    };
    operation.spec.input.schema = Schema::of(SchemaKind::Object {
        properties: IndexMap::from([
            (
                "screen".to_owned(),
                argument("Screen ID, as sanitize_key() leaves it."),
            ),
            (
                "referer".to_owned(),
                argument(concat!(
                    "The list Screen Options were applied on: a path relative to the admin, or a URL. With it, ",
                    "the answer says where the list goes next (a string; default \"\").",
                )),
            ),
        ]),
        additional_properties: true,
    });
    operation
}

/// Declares the plugin screens' route parameter, `page` (the plugin page's slug, `$plugin_page`, as one path segment,
/// percent-encoded; the route always has it), on its input; the other query arguments are the page's `$_GET`.
/// Declared, not constrained (`Any`, not required): the handler reads it.
fn plugin_page_args(mut operation: ShellOperation) -> ShellOperation {
    operation.spec.input.schema = Schema::of(SchemaKind::Object {
        properties: IndexMap::from([(
            "page".to_owned(),
            Property {
                schema: Schema {
                    description: Some(
                        "The plugin page's slug, as one path segment (a / in it percent-encoded as %2F)."
                            .to_owned(),
                    ),
                    ..Schema::of(SchemaKind::Any)
                },
                required: false,
            },
        )]),
        additional_properties: true,
    });
    operation
}

/// Declares the plugin screen post's arguments on its input: the route's `page` and `action_url` (the form's `action`
/// as the page printed it; empty or absent for the page itself). The body is the form, form-encoded. Declared, not
/// constrained (`Any`, not required): the handler reads them.
fn screen_post_args(operation: ShellOperation) -> ShellOperation {
    let mut operation = plugin_page_args(operation);
    if let SchemaKind::Object { properties, .. } = &mut operation.spec.input.schema.kind {
        properties.insert(
            "action_url".to_owned(),
            Property {
                schema: Schema {
                    description: Some(
                        "The form's action URL as the page printed it: the page itself (empty), options.php or admin-post.php, in the site's wp-admin/."
                            .to_owned(),
                    ),
                    ..Schema::of(SchemaKind::Any)
                },
                required: false,
            },
        );
    }
    operation
}

/// The neutral value as its own value object: the handler reads the request, not a typed input.
pub struct Neutral;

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
pub struct Everyone;

impl PermissionCheck for Everyone {
    fn check(&self, _: &Caller, _: &dyn Any) -> Result<(), OperationError> {
        Ok(())
    }
}
