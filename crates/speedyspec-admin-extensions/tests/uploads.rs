//! The upload routes: `POST {plugins,themes}/upload`, `POST {plugins,themes}/upload/{package}` and
//! `DELETE {plugins,themes}/upload/{package}`.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, PLUGINS_UPLOAD, PLUGINS_UPLOAD_CANCEL, PLUGINS_UPLOAD_PACKAGE,
    THEMES_UPLOAD, THEMES_UPLOAD_CANCEL, THEMES_UPLOAD_PACKAGE, extensions_operations,
    extensions_registrar,
};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_themes_contracts::{ThemeData, ThemeError};
use speedyspec_wp_upgrader_contracts::{InstallOutcome, PackageError, UpgraderError, UploadedFile};

use support::{
    FakeFilesystem, FakeHelpers, FakePackages, FakePlugins, FakeThemes, FakeUpgrader, World,
    php_array, php_str, s,
};

const USER: u64 = 7;

/// The areas each test binds; `None` is unbound.
struct Setup {
    world: Rc<World>,
    plugins: Option<Rc<FakePlugins>>,
    themes: Option<Rc<FakeThemes>>,
    upgrader: Option<Rc<FakeUpgrader>>,
    packages: Option<Rc<FakePackages>>,
    fs: Option<Rc<FakeFilesystem>>,
}

impl Setup {
    /// User 7 may upload and install plugins and themes, and activate plugins; the request carries `hello.zip` as
    /// `pluginzip` and `twentyten.zip` as `themezip`; the upgrader installs without asking for credentials.
    fn new() -> Setup {
        let mut world = World::new();
        world.helpers = Rc::new(FakeHelpers {
            user: USER,
            ..FakeHelpers::default()
        });
        for cap in [
            "upload_plugins",
            "install_plugins",
            "upload_themes",
            "install_themes",
            "activate_plugin",
            "switch_themes",
        ] {
            world.identity.grant(USER, cap);
        }
        for (field, name) in [("pluginzip", "hello.zip"), ("themezip", "twentyten.zip")] {
            world.files.files.borrow_mut().insert(
                field.into(),
                UploadedFile {
                    name: name.into(),
                    tmp_path: format!("/tmp/php{field}").into(),
                    size: 10,
                    error: 0,
                },
            );
        }
        let upgrader = FakeUpgrader::default();
        upgrader.asks_credentials.set(false);
        Setup {
            world: Rc::new(world),
            plugins: Some(Rc::new(FakePlugins::default())),
            themes: Some(Rc::new(FakeThemes::default())),
            upgrader: Some(Rc::new(upgrader)),
            packages: Some(Rc::new(FakePackages::default())),
            fs: None,
        }
    }

    fn packages(&self) -> &FakePackages {
        self.packages.as_deref().unwrap()
    }

    fn upgrader(&self) -> &FakeUpgrader {
        self.upgrader.as_deref().unwrap()
    }

    /// The upgrader answers `outcome` to an install.
    fn installs(&self, outcome: InstallOutcome) {
        *self.upgrader().installed.borrow_mut() = Some(outcome);
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let (plugins, themes, upgrader, packages, fs) = (
            self.plugins.clone(),
            self.themes.clone(),
            self.upgrader.clone(),
            self.packages.clone(),
            self.fs.clone(),
        );
        Rc::new(move || {
            let mut ports = world.ports();
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.themes = themes.clone().map(|t| t as _);
            ports.upgrader = upgrader.clone().map(|u| u as _);
            ports.packages = packages.clone().map(|p| p as _);
            ports.filesystem = fs.clone().map(|f| f as _);
            ports
        })
    }

    /// `method` on the route named `name`, as `user`, with the `package` path parameter when given: through the
    /// operation the registrar names, or the plain handler.
    fn send(
        &self,
        name: &str,
        method: RestMethod,
        user: Option<u64>,
        package: Option<u64>,
        body: Value,
    ) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == name)
            .expect("the route is registered");
        assert_eq!(registered.methods, vec![method]);
        let call = AdminCall {
            route: RouteName::new(name).unwrap(),
            method,
            path_params: package
                .map(|id| BTreeMap::from([("package".to_owned(), s(&id.to_string()))]))
                .unwrap_or_default(),
            query: BTreeMap::new(),
            body,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        match registered.handler {
            RouteHandler::Operation(operation) => {
                let operation = extensions_operations(self.factory())
                    .into_iter()
                    .find(|o| o.spec.name.as_str() == operation)
                    .expect("the operation");
                assert_eq!(operation.spec.kind, Kind::Command);
                assert!(operation.spec.exposed_on("rest"));
                operation.handler.handle(&call).expect("an answer")
            }
            RouteHandler::Plain(handler) => handler.handle(&call).expect("an answer"),
        }
    }

    fn upload(&self, name: &str) -> AdminReply {
        self.send(name, RestMethod::Post, Some(USER), None, empty())
    }

    fn install(&self, name: &str, package: u64, body: Value) -> AdminReply {
        self.send(name, RestMethod::Post, Some(USER), Some(package), body)
    }

    fn cancel(&self, name: &str, package: u64) -> AdminReply {
        self.send(name, RestMethod::Delete, Some(USER), Some(package), empty())
    }
}

fn empty() -> Value {
    Value::Map(IndexMap::new())
}

fn code(reply: &AdminReply) -> Value {
    reply.body.get("code").cloned().unwrap_or(Value::Null)
}

fn data(reply: &AdminReply) -> Value {
    reply.body.get("data").cloned().unwrap_or(Value::Null)
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

/// The error answer `code` with `status` and nothing else in its data.
fn assert_text_error(reply: &AdminReply, status: u16, error: &str, text: &str) {
    assert_eq!(reply.status, status, "{reply:?}");
    assert_eq!(code(reply), s(error), "{reply:?}");
    assert_eq!(reply.body.get("message"), Some(&s(text)));
    assert_eq!(
        data(reply),
        Value::map([("status", Value::Int(i64::from(status)))])
    );
}

fn installed(item: &str) -> InstallOutcome {
    InstallOutcome {
        installed: true,
        skin_result: None,
        source_selection_error: None,
        item: Some(item.into()),
        destination_name: Some(item.split('/').next().unwrap().into()),
        new_data: None,
    }
}

fn not_installed(error: UpgraderError) -> InstallOutcome {
    InstallOutcome {
        installed: false,
        skin_result: Some(error),
        source_selection_error: None,
        item: None,
        destination_name: None,
        new_data: None,
    }
}

fn upgrader_error(code: &str, message: &str, data: PhpValue) -> UpgraderError {
    UpgraderError {
        code: code.into(),
        message: message.into(),
        data,
    }
}

/// The upgrader found the folder installed and read the uploaded package's headers.
fn folder_exists(folder: &str, new: PhpValue) -> InstallOutcome {
    InstallOutcome {
        new_data: Some(new),
        ..not_installed(upgrader_error(
            "folder_exists",
            "Destination folder already exists.",
            php_str(folder),
        ))
    }
}

fn hello_headers(version: &str) -> PhpValue {
    php_array(vec![
        ("Name", php_str("Hello")),
        ("Version", php_str(version)),
        ("Author", php_str("Acme")),
        ("RequiresWP", php_str("")),
        ("RequiresPHP", php_str("")),
    ])
}

/// Every operation route's parameters (`(?P<name>…)`) are inputs of its operation, so the REST transport binds the
/// route: an undeclared one is refused and the route is never served.
#[test]
fn operation_routes_declare_their_parameters() {
    let setup = Setup::new();
    let routes = MemoryRouteRegistry::new();
    extensions_registrar(setup.factory())(&MemoryPageRegistry::new(), &routes);
    let operations = extensions_operations(setup.factory());
    for route in routes.routes() {
        let RouteHandler::Operation(name) = &route.handler else {
            continue;
        };
        let operation = operations
            .iter()
            .find(|o| o.spec.name.as_str() == name)
            .expect("the operation");
        let speedyspec_operation_contracts::SchemaKind::Object { properties, .. } =
            &operation.spec.input.schema.kind
        else {
            panic!("{name}: the input is not an object");
        };
        for parameter in route.route.split("(?P<").skip(1) {
            let parameter = parameter.split('>').next().unwrap_or_default();
            assert!(
                properties.contains_key(parameter),
                "{name}: the route parameter {parameter} is not an input"
            );
        }
    }
}

#[test]
fn upload_needs_upload_and_install_caps() {
    let setup = Setup::new();
    let text = "Sorry, you are not allowed to install plugins on this site.";

    let reply = setup.send(PLUGINS_UPLOAD, RestMethod::Post, None, None, empty());
    assert_eq!(reply.status, 401, "{reply:?}");
    assert_eq!(code(&reply), s("rest_not_logged_in"));

    setup.world.identity.revoke(USER, "upload_plugins");
    assert_text_error(&setup.upload(PLUGINS_UPLOAD), 403, "plugin_forbidden", text);
    setup.world.identity.grant(USER, "upload_plugins");
    setup.world.identity.revoke(USER, "install_plugins");
    assert_text_error(&setup.upload(PLUGINS_UPLOAD), 403, "plugin_forbidden", text);
    assert_text_error(
        &setup.install(PLUGINS_UPLOAD_PACKAGE, 100, empty()),
        403,
        "plugin_forbidden",
        text,
    );

    setup.world.identity.revoke(USER, "upload_themes");
    assert_text_error(
        &setup.upload(THEMES_UPLOAD),
        403,
        "theme_install_forbidden",
        "Sorry, you are not allowed to install themes on this site.",
    );

    // Nothing was stored, looked up or installed.
    assert!(setup.packages().calls.borrow().is_empty());
    assert!(setup.upgrader().calls.borrow().is_empty());
}

#[test]
fn missing_file_is_400_upload_missing() {
    let setup = Setup::new();
    setup.world.files.files.borrow_mut().remove("pluginzip");
    assert_text_error(
        &setup.upload(PLUGINS_UPLOAD),
        400,
        "upload_missing",
        "Please select a file",
    );

    // A file without a temporary file, or named "0", is missing too.
    setup.world.files.files.borrow_mut().insert(
        "themezip".into(),
        UploadedFile {
            name: "0".into(),
            tmp_path: "/tmp/x".into(),
            size: 1,
            error: 0,
        },
    );
    assert_text_error(
        &setup.upload(THEMES_UPLOAD),
        400,
        "upload_missing",
        "Please select a file",
    );
    assert!(setup.packages().calls.borrow().is_empty());
}

#[test]
fn non_zip_is_400() {
    let setup = Setup::new();
    setup
        .world
        .files
        .files
        .borrow_mut()
        .get_mut("pluginzip")
        .unwrap()
        .name = "hello.tar.gz".into();
    assert_text_error(
        &setup.upload(PLUGINS_UPLOAD),
        400,
        "upload_not_zip",
        "Only .zip archives may be uploaded.",
    );
    assert!(setup.packages().calls.borrow().is_empty());

    // The extension's case does not matter.
    setup
        .world
        .files
        .files
        .borrow_mut()
        .get_mut("pluginzip")
        .unwrap()
        .name = "HELLO.ZIP".into();
    setup.installs(installed("hello/hello.php"));
    assert_eq!(setup.upload(PLUGINS_UPLOAD).status, 200);
}

#[test]
fn store_error_keeps_its_code() {
    let setup = Setup::new();
    *setup.packages().store_error.borrow_mut() = Some(PackageError {
        code: "incompatible_archive".into(),
        message: "Incompatible Archive.".into(),
    });
    assert_text_error(
        &setup.upload(PLUGINS_UPLOAD),
        400,
        "incompatible_archive",
        "Incompatible Archive.",
    );
    assert_eq!(*setup.packages().calls.borrow(), vec!["store hello.zip 7"]);
    assert!(setup.upgrader().calls.borrow().is_empty());
}

#[test]
fn installed_deletes_the_package() {
    let setup = Setup::new();
    setup.installs(installed("hello/hello.php"));

    let reply = setup.upload(PLUGINS_UPLOAD);

    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        keys(&reply.body),
        vec![
            "heading",
            "log",
            "result",
            "overwrite",
            "actions",
            "actionsHtml",
            "package"
        ]
    );
    assert_eq!(
        reply.body.get("heading"),
        Some(&s("Installing plugin from uploaded file: hello.zip"))
    );
    assert_eq!(reply.body.get("result"), Some(&s("installed")));
    assert_eq!(reply.body.get("overwrite"), Some(&Value::Null));
    assert_eq!(reply.body.get("actionsHtml"), Some(&Value::Null));
    assert_eq!(reply.body.get("package"), Some(&Value::Int(100)));
    let actions = reply.body.get("actions").cloned().unwrap();
    let keys_of: Vec<Value> = match &actions {
        Value::List(items) => items.iter().filter_map(|a| a.get("key").cloned()).collect(),
        other => panic!("not a list: {other:?}"),
    };
    assert_eq!(keys_of, vec![s("activate_plugin"), s("plugins_page")]);
    assert_eq!(
        *setup.upgrader().calls.borrow(),
        vec![r#"install_plugin Local("/uploads/hello.zip") """#]
    );
    assert_eq!(
        *setup.packages().calls.borrow(),
        vec!["store hello.zip 7", "find 100", "delete 100"]
    );

    // A theme: its actions, and the package deleted too.
    setup
        .themes
        .as_ref()
        .unwrap()
        .install("twentyten", "Twenty Ten", false);
    setup.installs(installed("twentyten"));
    let reply = setup.upload(THEMES_UPLOAD);
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body.get("heading"),
        Some(&s("Installing theme from uploaded file: twentyten.zip"))
    );
    assert_eq!(reply.body.get("result"), Some(&s("installed")));
    assert_ne!(reply.body.get("actions"), Some(&Value::List(Vec::new())));
    assert_eq!(reply.body.get("package"), Some(&Value::Int(100)));
    assert_eq!(
        setup.packages().calls.borrow()[3..],
        ["store twentyten.zip 7", "find 100", "delete 100"]
    );
    assert_eq!(
        setup
            .world
            .hooks
            .args_of("install_theme_complete_actions")
            .len(),
        1
    );
}

#[test]
fn failed_install_deletes_the_package_and_answers_200_failed() {
    let setup = Setup::new();
    setup.installs(not_installed(upgrader_error(
        "incompatible_archive_no_plugins",
        "Plugin installation failed.",
        PhpValue::Null,
    )));
    *setup.upgrader().skin_errors.borrow_mut() = vec![upgrader_error(
        "incompatible_archive_no_plugins",
        "No valid plugins were found.",
        PhpValue::Null,
    )];

    let reply = setup.upload(PLUGINS_UPLOAD);

    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body.get("result"), Some(&s("failed")));
    assert_eq!(
        reply.body.get("log"),
        Some(&Value::List(vec![s("No valid plugins were found.")]))
    );
    // Activate is dropped on failure.
    let actions = reply.body.get("actions").cloned().unwrap();
    assert!(
        !format!("{actions:?}").contains("activate_plugin"),
        "{actions:?}"
    );
    assert_eq!(
        *setup.packages().calls.borrow(),
        vec!["store hello.zip 7", "find 100", "delete 100"]
    );
}

#[test]
fn folder_exists_answers_exists_with_comparison_and_keeps_the_package() {
    let setup = Setup::new();
    setup
        .plugins
        .as_ref()
        .unwrap()
        .install("hello/hello.php", "Hello");
    setup.installs(folder_exists(
        "/var/www/wp-content/plugins/hello/",
        hello_headers("2.0"),
    ));

    let reply = setup.upload(PLUGINS_UPLOAD);

    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body.get("result"), Some(&s("exists")));
    let overwrite = reply.body.get("overwrite").cloned().unwrap();
    assert_eq!(
        overwrite.get("heading"),
        Some(&s("This plugin is already installed."))
    );
    assert_eq!(overwrite.get("action"), Some(&s("update-plugin")));
    assert_eq!(reply.body.get("actions"), Some(&Value::List(Vec::new())));
    assert_eq!(reply.body.get("package"), Some(&Value::Int(100)));
    // The package is kept for the overwrite.
    assert_eq!(
        *setup.packages().calls.borrow(),
        vec!["store hello.zip 7", "find 100"]
    );

    // A theme: the installed theme's error is logged before the comparison.
    let themes = setup.themes.as_ref().unwrap();
    themes.broken.borrow_mut().push(ThemeData {
        stylesheet: "twentyten".into(),
        template: "twentyten".into(),
        name: "Twenty Ten".into(),
        version: "1.0".into(),
        errors: Some(ThemeError {
            code: "theme_no_index".into(),
            message: "Template is missing.".into(),
            data: PhpValue::Null,
        }),
        ..ThemeData::default()
    });
    setup.installs(folder_exists(
        "/var/www/wp-content/themes/twentyten",
        php_array(vec![
            ("Name", php_str("Twenty Ten")),
            ("Version", php_str("1.1")),
        ]),
    ));
    let reply = setup.upload(THEMES_UPLOAD);
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body.get("result"), Some(&s("exists")));
    assert_eq!(
        reply.body.get("log"),
        Some(&Value::List(vec![s(
            "The active theme has the following error: \"Template is missing.\"."
        )]))
    );
    let overwrite = reply.body.get("overwrite").cloned().unwrap();
    assert_eq!(
        overwrite.get("heading"),
        Some(&s("This theme is already installed."))
    );
    assert!(
        !setup
            .packages()
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("delete"))
    );
}

#[test]
fn overwrite_blocked_is_400_overwrite_blocked() {
    let setup = Setup::new();
    setup.packages().keep(42, USER, true, true);
    let reason = "The PHP version on your server is 7.4, however the uploaded plugin requires 8.1.";
    setup.installs(InstallOutcome {
        source_selection_error: Some(upgrader_error(
            "incompatible_php_required_version",
            "The package could not be installed because it's not supported by the currently installed PHP version.",
            php_str(reason),
        )),
        ..not_installed(upgrader_error(
            "incompatible_php_required_version",
            "The package could not be installed.",
            PhpValue::Null,
        ))
    });

    let reply = setup.install(
        PLUGINS_UPLOAD_PACKAGE,
        42,
        Value::map([("overwrite", s("update-plugin"))]),
    );
    assert_text_error(&reply, 400, "plugin_overwrite_blocked", reason);
    assert_eq!(
        *setup.upgrader().calls.borrow(),
        vec![r#"install_plugin Local("/uploads/package-42.zip") "update-plugin""#]
    );

    // Without an overwrite the requirement check is not watched (the failed install deletes its package).
    setup.packages().keep(43, USER, true, true);
    let reply = setup.install(PLUGINS_UPLOAD_PACKAGE, 43, empty());
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(reply.body.get("result"), Some(&s("failed")));

    // An overwrite the family does not offer is refused by the schema.
    let reply = setup.install(
        PLUGINS_UPLOAD_PACKAGE,
        43,
        Value::map([("overwrite", s("update-theme"))]),
    );
    assert_eq!(code(&reply), s("rest_invalid_param"));
    // `rest_not_in_enum` carries no data in the reference.
    let overwrite = data(&reply)
        .get("details")
        .and_then(|d| d.get("overwrite"))
        .cloned();
    assert_eq!(
        overwrite.as_ref().and_then(|d| d.get("code")),
        Some(&s("rest_not_in_enum"))
    );
    assert_eq!(
        overwrite.as_ref().and_then(|d| d.get("data")),
        Some(&Value::Null)
    );
}

#[test]
fn credentials_needed_carries_the_package_id() {
    let mut setup = Setup::new();
    setup.fs = Some(Rc::new(FakeFilesystem::default()));
    setup.upgrader().asks_credentials.set(true);

    let reply = setup.upload(PLUGINS_UPLOAD);

    assert_eq!(reply.status, 400, "{reply:?}");
    assert_eq!(code(&reply), s("fs_credentials_required"));
    assert_eq!(keys(&data(&reply)), vec!["status", "form", "package"]);
    assert_eq!(data(&reply).get("package"), Some(&Value::Int(100)));
    let form = data(&reply).get("form").cloned().unwrap();
    assert_eq!(form.get("headingLevel"), Some(&Value::Int(1)));
    // The package is kept for the retry.
    assert_eq!(
        *setup.packages().calls.borrow(),
        vec!["store hello.zip 7", "find 100"]
    );

    // The retry on the stored package, for a theme: the heading at level 2.
    setup.packages().keep(43, USER, true, true);
    let reply = setup.install(THEMES_UPLOAD_PACKAGE, 43, empty());
    assert_eq!(code(&reply), s("fs_credentials_required"));
    assert_eq!(data(&reply).get("package"), Some(&Value::Int(43)));
    let form = data(&reply).get("form").cloned().unwrap();
    assert_eq!(form.get("headingLevel"), Some(&Value::Int(2)));
}

/// A `{package}` route refuses `package` with 403 `package_forbidden` before anything runs.
fn assert_forbidden_package(setup: &Setup, package: u64) {
    for name in [PLUGINS_UPLOAD_PACKAGE, THEMES_UPLOAD_PACKAGE] {
        assert_text_error(
            &setup.install(name, package, empty()),
            403,
            "package_forbidden",
            "Please select a file",
        );
    }
    for name in [PLUGINS_UPLOAD_CANCEL, THEMES_UPLOAD_CANCEL] {
        assert_text_error(
            &setup.cancel(name, package),
            403,
            "package_forbidden",
            "Please select a file",
        );
    }
    assert!(setup.upgrader().calls.borrow().is_empty());
    assert!(
        !setup
            .packages()
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("delete") || c.starts_with("store")),
        "{:?}",
        setup.packages().calls.borrow()
    );
}

#[test]
fn another_users_package_is_403() {
    let setup = Setup::new();
    setup.packages().keep(42, 8, true, true);
    assert_forbidden_package(&setup, 42);
}

#[test]
fn public_attachment_is_403() {
    let setup = Setup::new();
    setup.packages().keep(42, USER, false, true);
    assert_forbidden_package(&setup, 42);
}

#[test]
fn non_upgrader_attachment_is_403() {
    let setup = Setup::new();
    setup.packages().keep(42, USER, true, false);
    assert_forbidden_package(&setup, 42);
}

#[test]
fn unknown_package_is_403() {
    let setup = Setup::new();
    assert_forbidden_package(&setup, 42);
}

#[test]
fn package_zero_is_403() {
    let setup = Setup::new();
    setup.packages().keep(0, USER, true, true);
    assert_forbidden_package(&setup, 0);
    // An ID of 0 is never looked up.
    assert!(setup.packages().calls.borrow().is_empty());
}

#[test]
fn cancel_deletes_and_redirects() {
    let setup = Setup::new();
    setup.packages().keep(42, USER, true, true);
    setup.packages().keep(43, USER, true, true);

    let reply = setup.cancel(PLUGINS_UPLOAD_CANCEL, 42);
    assert_eq!(reply.status, 200, "{reply:?}");
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", s("plugin-install.php")),
            ("location", Value::Null)
        ])
    );
    let reply = setup.cancel(THEMES_UPLOAD_CANCEL, 43);
    assert_eq!(
        reply.body,
        Value::map([
            ("redirect", s("theme-install.php")),
            ("location", Value::Null)
        ])
    );
    assert_eq!(
        *setup.packages().calls.borrow(),
        vec!["find 42", "delete 42", "find 43", "delete 43"]
    );
    // Under the write runner, redirects recorded.
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("plugin".to_owned(), true), ("theme".to_owned(), true)]
    );
}

#[test]
fn cancel_failure_is_500() {
    let setup = Setup::new();
    setup.packages().keep(42, USER, true, true);
    setup.packages().delete_fails.set(true);
    assert_text_error(
        &setup.cancel(PLUGINS_UPLOAD_CANCEL, 42),
        500,
        "package_delete_failed",
        "An error has occurred. Please reload the page and try again.",
    );
}

#[test]
fn unbound_upgrader_is_501_before_storing() {
    let unavailable = |reply: &AdminReply, area: &str| {
        assert_eq!(reply.status, 501, "{reply:?}");
        assert_eq!(code(reply), s("ss_admin_unavailable"));
        assert_eq!(data(reply).get("area"), Some(&s(area)));
    };

    let mut setup = Setup::new();
    setup.upgrader = None;
    unavailable(&setup.upload(PLUGINS_UPLOAD), "upgrader");
    unavailable(&setup.upload(THEMES_UPLOAD), "upgrader");
    unavailable(
        &setup.install(PLUGINS_UPLOAD_PACKAGE, 42, empty()),
        "upgrader",
    );
    unavailable(&setup.cancel(PLUGINS_UPLOAD_CANCEL, 42), "upgrader");
    assert!(setup.packages().calls.borrow().is_empty());

    // The family's area too, before the file is stored.
    let mut setup = Setup::new();
    setup.plugins = None;
    unavailable(&setup.upload(PLUGINS_UPLOAD), "plugins");
    assert!(setup.packages().calls.borrow().is_empty());
    setup.packages().keep(42, USER, true, true);
    unavailable(
        &setup.install(PLUGINS_UPLOAD_PACKAGE, 42, empty()),
        "plugins",
    );
    // Cancelling needs no plugins.
    assert_eq!(setup.cancel(PLUGINS_UPLOAD_CANCEL, 42).status, 200);

    let mut setup = Setup::new();
    setup.packages = None;
    let reply = setup.send(PLUGINS_UPLOAD, RestMethod::Post, Some(USER), None, empty());
    unavailable(&reply, "upgrader");
    assert!(setup.upgrader().calls.borrow().is_empty());
}
