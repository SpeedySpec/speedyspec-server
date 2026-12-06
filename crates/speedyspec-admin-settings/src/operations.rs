//! The settings routes and their operations. Each screen is read with `GET` and saved with `POST`, `PUT` or `PATCH`
//! on `/settings/{segment}`, as the operations `ss-admin-api/settings-{segment}-read` and `…-update`, which fire the
//! hooks the route table gives (the reference's, plus each option's `sanitize_option_{option}` on a save). The privacy
//! screen's three routes are operations over its own handlers.

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
    RouteName,
};
use speedyspec_admin_shell::{ShellOperation, admin_operation};
use speedyspec_operation_contracts::{Kind, Property, Schema, SchemaKind};
use speedyspec_rest_contracts::RestMethod;

use crate::pages::privacy_page_args;
use crate::{
    AllSettings, ArgSchema, CreatePrivacyPage, DiscussionSettings, DismissPendingAdminEmail,
    GeneralPreview, GeneralSettings, MediaSettings, PrivacySettings, ReadingSettings,
    SetPrivacyPage, SettingsController, SettingsPage, SettingsPortsFactory, WritingSettings,
};

/// The general screen's preview, a plain route.
pub const GENERAL_PREVIEW: &str = "ss-admin-api/settings-general-preview";

/// The general screen's pending admin email, a plain route.
pub const GENERAL_PENDING_ADMIN_EMAIL: &str = "ss-admin-api/settings-general-pending-admin-email";

/// The privacy screen's read (`GET settings/privacy`).
pub const PRIVACY_READ: &str = "ss-admin-api/settings-privacy-read";

/// The privacy screen's page choice (`POST settings/privacy`).
pub const PRIVACY_UPDATE: &str = "ss-admin-api/settings-privacy-update";

/// The privacy screen's page creation (`POST settings/privacy/page`).
pub const PRIVACY_PAGE_CREATE: &str = "ss-admin-api/settings-privacy-page-create";

/// The hooks of `settings/privacy`: the page load's, then the select's.
const PRIVACY_HOOKS: [&str; 4] = [
    "admin_menu",
    "admin_init",
    "wp_dropdown_pages",
    "list_pages",
];

/// The hooks of `settings/privacy/page`: the page load's.
const PRIVACY_PAGE_HOOKS: [&str; 2] = ["admin_menu", "admin_init"];

/// One settings screen's routes: its path segment, its option group and the hooks its routes fire.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsRoute {
    /// `/settings/{segment}`.
    pub segment: &'static str,
    /// The option group (`options` for `settings/all`).
    pub page: &'static str,
    pub hooks: &'static [&'static str],
}

impl SettingsRoute {
    /// `ss-admin-api/settings-{segment}-read`.
    pub fn read_name(&self) -> String {
        format!("ss-admin-api/settings-{}-read", self.segment)
    }

    /// `ss-admin-api/settings-{segment}-update`.
    pub fn update_name(&self) -> String {
        format!("ss-admin-api/settings-{}-update", self.segment)
    }
}

/// The settings screens' routes, from the reference's route table.
pub const SETTINGS_ROUTES: [SettingsRoute; 6] = [
    SettingsRoute {
        segment: "general",
        page: "general",
        hooks: &[
            "admin_menu",
            "admin_init",
            "current_screen",
            "option_page_capability_general",
            "date_formats",
            "time_formats",
            "default_role_dropdown_excluded_roles",
        ],
    },
    SettingsRoute {
        segment: "media",
        page: "media",
        hooks: &[
            "admin_menu",
            "admin_init",
            "current_screen",
            "option_page_capability_media",
        ],
    },
    SettingsRoute {
        segment: "writing",
        page: "writing",
        hooks: &[
            "admin_menu",
            "admin_init",
            "current_screen",
            "option_page_capability_writing",
            "enable_post_by_email_configuration",
            "enable_update_services_configuration",
            "list_cats",
        ],
    },
    SettingsRoute {
        segment: "reading",
        page: "reading",
        hooks: &[
            "admin_menu",
            "admin_init",
            "current_screen",
            "option_page_capability_reading",
            "blog_privacy_selector",
            "list_pages",
        ],
    },
    SettingsRoute {
        segment: "discussion",
        page: "discussion",
        hooks: &[
            "admin_menu",
            "admin_init",
            "current_screen",
            "option_page_capability_discussion",
            "thread_comments_depth_max",
            "avatar_defaults",
            "default_avatar_select",
        ],
    },
    SettingsRoute {
        segment: "all",
        page: "options",
        hooks: &["option_page_capability_options", "admin_init"],
    },
];

/// The hooks the routes of option group `page` fire: the route table's, or for a group the table does not have, those
/// every settings screen fires.
pub(crate) fn route_hooks(page: &str) -> Vec<String> {
    match SETTINGS_ROUTES.iter().find(|route| route.page == page) {
        Some(route) => route.hooks.iter().map(|h| (*h).to_owned()).collect(),
        None => vec![
            "admin_menu".into(),
            "admin_init".into(),
            "current_screen".into(),
            format!("option_page_capability_{page}"),
        ],
    }
}

/// The page Strategy of option group `page`, once its screen is ported. Each screen's task adds its own.
fn strategy(page: &str) -> Option<Rc<dyn SettingsPage>> {
    match page {
        "general" => Some(Rc::new(GeneralSettings)),
        "media" => Some(Rc::new(MediaSettings::default())),
        "writing" => Some(Rc::new(WritingSettings::default())),
        "reading" => Some(Rc::new(ReadingSettings)),
        "discussion" => Some(Rc::new(DiscussionSettings)),
        "options" => Some(Rc::new(AllSettings)),
        _ => None,
    }
}

/// The screens served: each route whose page Strategy exists.
fn screens() -> Vec<(&'static SettingsRoute, Rc<dyn SettingsPage>)> {
    SETTINGS_ROUTES
        .iter()
        .filter_map(|route| strategy(route.page).map(|page| (route, page)))
        .collect()
}

/// The settings routes, registered at the start of every request: each screen's read and update routes, the privacy
/// screen's routes, then the plain routes (the general screen's preview and pending admin email), which answer through
/// `ports`.
pub fn settings_registrar(ports: SettingsPortsFactory) -> Registrar {
    Rc::new(move |_pages, routes| {
        for (route, _) in screens() {
            for admin_route in screen_routes(route) {
                // The settings routes' patterns always compile.
                let _ = routes.register(admin_route);
            }
        }
        for admin_route in privacy_routes() {
            let _ = routes.register(admin_route);
        }
        for admin_route in plain_routes(&ports) {
            let _ = routes.register(admin_route);
        }
    })
}

/// The plain routes: no hook of their own fires (their filters fire inside helpers and the options API).
fn plain_routes(ports: &SettingsPortsFactory) -> [AdminRoute; 2] {
    let plain =
        |name: &str, route: &str, method: RestMethod, handler: Rc<dyn PlainRouteHandler>| {
            AdminRoute {
                name: RouteName::new(name).expect("the settings route names are valid"),
                route: route.into(),
                methods: vec![method],
                handler: RouteHandler::Plain(handler),
                capability: None,
                hooks: Vec::new(),
            }
        };
    [
        plain(
            GENERAL_PREVIEW,
            "/settings/general/preview",
            RestMethod::Get,
            Rc::new(GeneralPreview {
                ports: ports.clone(),
            }),
        ),
        plain(
            GENERAL_PENDING_ADMIN_EMAIL,
            "/settings/general/pending-admin-email",
            RestMethod::Delete,
            Rc::new(DismissPendingAdminEmail {
                ports: ports.clone(),
            }),
        ),
    ]
}

/// The settings operations, answering through the ports `ports` builds: each screen's, then the privacy screen's.
pub fn settings_operations(ports: SettingsPortsFactory) -> Vec<ShellOperation> {
    let mut operations: Vec<ShellOperation> = screens()
        .into_iter()
        .flat_map(|(route, page)| screen_operations(route, page, ports.clone()))
        .collect();
    operations.extend(privacy_operations(ports));
    operations
}

/// The privacy screen's routes: `GET` and `POST` on `/settings/privacy`, `POST` on `/settings/privacy/page`.
fn privacy_routes() -> [AdminRoute; 3] {
    let admin_route = |name: &str, route: &str, method: RestMethod, hooks: &[&str]| AdminRoute {
        name: RouteName::new(name).expect("the settings route names are valid"),
        route: route.into(),
        methods: vec![method],
        handler: RouteHandler::Operation(name.to_owned()),
        capability: None,
        hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
    };
    [
        admin_route(
            PRIVACY_READ,
            "/settings/privacy",
            RestMethod::Get,
            &PRIVACY_HOOKS,
        ),
        admin_route(
            PRIVACY_UPDATE,
            "/settings/privacy",
            RestMethod::Post,
            &PRIVACY_HOOKS,
        ),
        admin_route(
            PRIVACY_PAGE_CREATE,
            "/settings/privacy/page",
            RestMethod::Post,
            &PRIVACY_PAGE_HOOKS,
        ),
    ]
}

/// The privacy screen's operations; the update's input declares `page` (not constrained: the handler checks it as the
/// reference's REST server does, with its codes and messages).
fn privacy_operations(ports: SettingsPortsFactory) -> [ShellOperation; 3] {
    let read = admin_operation(
        PRIVACY_READ,
        Kind::Query,
        "Privacy settings",
        "The Privacy Policy page, its state, the pages to choose from and the notices about it.",
        Rc::new(PrivacySettings {
            ports: ports.clone(),
        }),
    );
    let mut update = admin_operation(
        PRIVACY_UPDATE,
        Kind::Command,
        "Set the Privacy Policy page",
        "Sets the Privacy Policy page, or none.",
        Rc::new(SetPrivacyPage {
            ports: ports.clone(),
        }),
    );
    if let SchemaKind::Object { properties, .. } = &mut update.spec.input.schema.kind {
        properties.extend(described_args(privacy_page_args()));
    }
    let create = admin_operation(
        PRIVACY_PAGE_CREATE,
        Kind::Command,
        "Create a Privacy Policy page",
        "Creates a draft Privacy Policy page with the suggested text, and sets it.",
        Rc::new(CreatePrivacyPage { ports }),
    );
    [read, update, create]
}

/// A screen's read and update routes.
fn screen_routes(route: &SettingsRoute) -> [AdminRoute; 2] {
    let admin_route = |name: String, methods: Vec<RestMethod>| AdminRoute {
        handler: RouteHandler::Operation(name.clone()),
        name: RouteName::new(&name).expect("the settings route names are valid"),
        route: format!("/settings/{}", route.segment),
        methods,
        capability: None,
        hooks: route.hooks.iter().map(|h| (*h).to_owned()).collect(),
    };
    [
        admin_route(route.read_name(), vec![RestMethod::Get]),
        admin_route(
            route.update_name(),
            vec![RestMethod::Post, RestMethod::Put, RestMethod::Patch],
        ),
    ]
}

/// A screen's read and update operations, over one controller.
fn screen_operations(
    route: &SettingsRoute,
    page: Rc<dyn SettingsPage>,
    ports: SettingsPortsFactory,
) -> [ShellOperation; 2] {
    let values = value_args(page.as_ref());
    let legacy = page.legacy_args();
    let controller = Rc::new(SettingsController { page, ports });
    let read = admin_operation(
        &route.read_name(),
        Kind::Query,
        &format!("{} settings", title(route.segment)),
        "The settings of the screen, its choices and the sections plugins added to it.",
        Rc::new(Read(controller.clone())),
    );
    let mut update = admin_operation(
        &route.update_name(),
        Kind::Command,
        &format!("Save {} settings", route.segment),
        if legacy {
            "Saves the fields given, and the controls plugins added to the screen."
        } else {
            "Saves the rows given."
        },
        Rc::new(Update(controller)),
    );
    if let SchemaKind::Object { properties, .. } = &mut update.spec.input.schema.kind {
        properties.extend(values);
        if legacy {
            properties.extend(legacy_args());
        }
    }
    [read, update]
}

/// The page's value properties (`get_value_properties()`), declared with their descriptions and not constrained
/// (`Any`): the controller checks them as the reference's REST server does, with its codes and messages.
fn value_args(page: &dyn SettingsPage) -> IndexMap<String, Property> {
    described_args(page.value_properties())
}

/// Each of `args` declared with its description and not constrained (`Any`).
fn described_args(args: &[(&str, ArgSchema)]) -> IndexMap<String, Property> {
    args.iter()
        .map(|(name, schema)| {
            let property = Property {
                schema: Schema {
                    description: Some(schema.description.to_owned()),
                    ..Schema::of(SchemaKind::Any)
                },
                required: false,
            };
            ((*name).to_owned(), property)
        })
        .collect()
}

/// `legacy` and `legacyNames`, declared as the reference describes them, not constrained (`Any`): the controller
/// reads them.
fn legacy_args() -> IndexMap<String, Property> {
    let argument = |description: &str| Property {
        schema: Schema {
            description: Some(description.to_owned()),
            ..Schema::of(SchemaKind::Any)
        },
        required: false,
    };
    IndexMap::from([
        (
            "legacy".to_owned(),
            argument(
                "Values of the controls plugins added to the screen, as name and value pairs in document order.",
            ),
        ),
        (
            "legacyNames".to_owned(),
            argument(concat!(
                "Names of all the controls plugins added to the screen, including unchecked ones: an option with ",
                "controls but no value is saved as empty, one without controls on the screen keeps its value.",
            )),
        ),
    ])
}

/// `general` as `General`.
fn title(segment: &str) -> String {
    let mut chars = segment.chars();
    chars
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + chars.as_str())
        .unwrap_or_default()
}

/// The read operation's handler.
struct Read(Rc<SettingsController>);

impl PlainRouteHandler for Read {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.0.read(call)
    }
}

/// The update operation's handler.
struct Update(Rc<SettingsController>);

impl PlainRouteHandler for Update {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        self.0.update(call)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use speedyspec_admin_shell::SettingsError;
    use speedyspec_operation_contracts::Value;

    use super::*;
    use crate::{SettingsPorts, SubmittedValues};

    struct Screen;

    impl SettingsPage for Screen {
        fn page(&self) -> &'static str {
            "options"
        }
        fn fields(&self, _: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
            unreachable!()
        }
        fn unavailable_fields(&self, _: &SettingsPorts) -> Result<Vec<&'static str>, AdminError> {
            unreachable!()
        }
        fn checkbox_values(&self) -> &'static [(&'static str, &'static str, Option<&'static str>)] {
            unreachable!()
        }
        fn settings(
            &self,
            _: &SettingsPorts,
            _: Option<u64>,
        ) -> Result<IndexMap<String, Value>, AdminError> {
            unreachable!()
        }
        fn save(
            &self,
            _: &SettingsPorts,
            _: SubmittedValues,
        ) -> Result<Vec<SettingsError>, AdminError> {
            unreachable!()
        }
    }

    fn all() -> &'static SettingsRoute {
        SETTINGS_ROUTES.iter().find(|r| r.segment == "all").unwrap()
    }

    #[test]
    fn names_come_from_the_route_segment() {
        let names: Vec<String> = SETTINGS_ROUTES
            .iter()
            .flat_map(|r| [r.read_name(), r.update_name()])
            .collect();
        assert_eq!(
            names,
            [
                "ss-admin-api/settings-general-read",
                "ss-admin-api/settings-general-update",
                "ss-admin-api/settings-media-read",
                "ss-admin-api/settings-media-update",
                "ss-admin-api/settings-writing-read",
                "ss-admin-api/settings-writing-update",
                "ss-admin-api/settings-reading-read",
                "ss-admin-api/settings-reading-update",
                "ss-admin-api/settings-discussion-read",
                "ss-admin-api/settings-discussion-update",
                "ss-admin-api/settings-all-read",
                "ss-admin-api/settings-all-update",
            ]
        );
        assert_eq!(all().page, "options");
    }

    #[test]
    fn a_screen_has_a_read_and_an_update_route() {
        let [read, update] = screen_routes(all());
        assert_eq!(read.name.as_str(), "ss-admin-api/settings-all-read");
        assert_eq!(read.route, "/settings/all");
        assert_eq!(read.methods, [RestMethod::Get]);
        assert!(
            matches!(&read.handler, RouteHandler::Operation(name) if name == "ss-admin-api/settings-all-read")
        );
        assert_eq!(update.name.as_str(), "ss-admin-api/settings-all-update");
        assert_eq!(update.route, "/settings/all");
        assert_eq!(
            update.methods,
            [RestMethod::Post, RestMethod::Put, RestMethod::Patch]
        );
        for route in [read, update] {
            assert_eq!(
                route.hooks,
                ["option_page_capability_options", "admin_init"]
            );
            assert_eq!(route.capability, None);
        }
    }

    #[test]
    fn a_screen_has_a_read_and_an_update_operation() {
        let ports: SettingsPortsFactory = Rc::new(|| unreachable!("built per call"));
        let [read, update] = screen_operations(all(), Rc::new(Screen), ports);
        assert_eq!(read.route.as_str(), "ss-admin-api/settings-all-read");
        assert_eq!(read.spec.kind, Kind::Query);
        assert_eq!(update.route.as_str(), "ss-admin-api/settings-all-update");
        assert_eq!(update.spec.kind, Kind::Command);
        for operation in [&read, &update] {
            assert_eq!(
                operation.spec.transports,
                Some(BTreeSet::from(["rest".to_owned()]))
            );
        }
        let SchemaKind::Object { properties, .. } = &update.spec.input.schema.kind else {
            panic!("an object");
        };
        assert_eq!(
            properties.keys().collect::<Vec<_>>(),
            ["legacy", "legacyNames"]
        );
    }

    #[test]
    fn a_group_outside_the_table_fires_the_shared_hooks() {
        assert_eq!(
            route_hooks("acme"),
            [
                "admin_menu",
                "admin_init",
                "current_screen",
                "option_page_capability_acme"
            ]
        );
    }
}
