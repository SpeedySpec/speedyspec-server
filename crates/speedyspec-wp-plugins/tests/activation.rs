//! Activation (`activate_plugin()`, `activate_plugins()`, `deactivate_plugins()`, `validate_active_plugins()`,
//! `resume_plugin()`, WordPress 7.2-RC2), over the contracts' fakes and a temporary directory of fixture plugins.

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value};
use speedyspec_wp_hooks_contracts::{HookValue, Key};
use speedyspec_wp_plugins::{
    Activation, ActivationDeps, ActivationError, ActiveList, Catalog, CatalogDeps, NetworkMap,
    PluginPaths, QueryArgs, SiteList, State, StateDeps, WpErrors,
};
use speedyspec_wp_plugins_contracts::testing::{
    FakeDependencies, FakeEnvironment, FakePausedPlugins, FakePluginCode, FakeTextDomains,
};
use speedyspec_wp_plugins_contracts::{
    CodeFailure, CodeFailureKind, PHP_EXCEPTION_CODE, PluginCode, PluginError, PluginFile,
};

mod common;

use common::{
    FakeBuiltWpError, FakeCache, FakeDiagnostics, FakeHooks, FakeOptions, FakeThrowables,
    FakeWpError, FakeWpErrors, KeepKses, Site, Thrown, list, map, plugin,
};

// ---------------------------------------------------------------------------------------------------------------
// Fakes.
// ---------------------------------------------------------------------------------------------------------------

/// [`FakePluginCode`], also logging each call (`code start_capture`, `code scrape:{file}`, `code fire:{hook}`,
/// `code finish_capture`) in the hooks' log, so its calls show among the option reads and writes.
struct LoggedCode {
    inner: FakePluginCode,
    hooks: Rc<FakeHooks>,
}

impl LoggedCode {
    fn log(&self, entry: String) {
        self.hooks.log.borrow_mut().push(format!("code {entry}"));
    }

    fn calls(&self) -> Vec<String> {
        self.inner.calls.borrow().clone()
    }

    fn fired(&self) -> Vec<(String, Vec<PhpValue>)> {
        self.inner.fired.borrow().clone()
    }
}

impl PluginCode for LoggedCode {
    fn start_capture(&self) {
        self.log("start_capture".to_owned());
        self.inner.start_capture();
    }
    fn finish_capture(&self) -> Vec<u8> {
        self.log("finish_capture".to_owned());
        self.inner.finish_capture()
    }
    fn discard_capture(&self) {
        self.log("discard_capture".to_owned());
        self.inner.discard_capture();
    }
    fn scrape(&self, file: &PluginFile) -> Result<(), CodeFailure> {
        self.log(format!("scrape:{}", file.as_str()));
        self.inner.scrape(file)
    }
    fn fire(&self, hook: &str, args: Vec<PhpValue>) -> Result<(), CodeFailure> {
        self.log(format!("fire:{hook}"));
        self.inner.fire(hook, args)
    }
}

/// `add_query_arg( $key, $value, $url )`, appending `&key=value` and recording each call.
#[derive(Default)]
struct FakeQueryArgs {
    calls: RefCell<Vec<(String, String, String)>>,
    error: Option<PluginError>,
}

impl QueryArgs for FakeQueryArgs {
    fn add_query_arg(&self, key: &str, value: &str, url: &str) -> Result<String, PluginError> {
        self.calls
            .borrow_mut()
            .push((key.to_owned(), value.to_owned(), url.to_owned()));
        match &self.error {
            Some(e) => Err(e.clone()),
            None => Ok(format!("{url}&{key}={value}")),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Fixtures.
// ---------------------------------------------------------------------------------------------------------------

const NOW: i64 = 1_700_000_000;

struct World {
    _site: Site,
    env: Rc<FakeEnvironment>,
    hooks: Rc<FakeHooks>,
    options: Rc<FakeOptions>,
    paused: Rc<FakePausedPlugins>,
    code: Rc<LoggedCode>,
    query: Rc<FakeQueryArgs>,
    activation: Activation,
}

#[derive(Default)]
struct Setup {
    multisite: bool,
    can_manage_network: bool,
    recovery_mode: bool,
    paused: Option<Vec<(String, PhpValue)>>,
    delete_error: Option<PluginError>,
    output: Vec<u8>,
    scrape_failures: Vec<(String, CodeFailure)>,
    fire_failures: Vec<(String, CodeFailure)>,
    query_error: Option<PluginError>,
    site: Vec<(&'static str, HookValue)>,
    network: Vec<(&'static str, HookValue)>,
}

fn world(setup: Setup) -> World {
    let site = Site::new();
    site.write("hello/hello.php", &plugin("Hello", ""));
    site.write("dep/dep.php", &plugin("Dep", ""));
    site.write("net/net.php", &plugin("Net", " * Network: true\n"));
    site.write("old/old.php", &plugin("Old", " * Requires PHP: 99.0\n"));

    let env = Rc::new(FakeEnvironment {
        dirs: site.dirs(),
        multisite: setup.multisite,
        can_manage_network_plugins: setup.can_manage_network,
        wp_version: "7.2-RC2".to_owned(),
        php_version: "8.5.12".to_owned(),
        now: NOW,
        update_php_url: "https://wordpress.org/support/update-php/".to_owned(),
        list_item_separator: ", ".to_owned(),
        ..FakeEnvironment::default()
    });
    let hooks = Rc::new(FakeHooks::default());
    let paths = Rc::new(RefCell::new(PluginPaths::new(
        site.dirs().plugins,
        site.dirs().must_use,
    )));
    let catalog = Rc::new(Catalog::new(CatalogDeps {
        env: env.clone(),
        cache: Rc::new(FakeCache::default()),
        hooks: hooks.clone(),
        diagnostics: Rc::new(FakeDiagnostics::default()),
        paths: paths.clone(),
        kses: Rc::new(KeepKses),
        text_domains: Rc::new(FakeTextDomains::default()),
        throwables: Rc::new(FakeThrowables),
    }));
    let options = Rc::new(FakeOptions {
        site: RefCell::new(
            setup
                .site
                .into_iter()
                .map(|(n, v)| (n.to_owned(), v))
                .collect(),
        ),
        network: RefCell::new(
            setup
                .network
                .into_iter()
                .map(|(n, v)| (n.to_owned(), v))
                .collect(),
        ),
        hooks: hooks.clone(),
    });
    let paused = Rc::new(FakePausedPlugins {
        recovery_mode: setup.recovery_mode,
        paused: RefCell::new(setup.paused),
        delete_error: setup.delete_error,
    });
    let state = Rc::new(State::new(StateDeps {
        env: env.clone(),
        options: options.clone(),
        network: options.clone(),
        hooks: hooks.clone(),
        paused: paused.clone(),
        dependencies: Rc::new(FakeDependencies::default()),
        paths,
        throwables: Rc::new(FakeThrowables),
        wp_errors: Rc::new(FakeWpErrors {
            hooks: Some(hooks.clone()),
        }),
        catalog,
    }));
    let code = Rc::new(LoggedCode {
        inner: FakePluginCode {
            output: RefCell::new(setup.output),
            scrape_failures: setup.scrape_failures,
            fire_failures: setup.fire_failures,
            ..FakePluginCode::default()
        },
        hooks: hooks.clone(),
    });
    let query = Rc::new(FakeQueryArgs {
        error: setup.query_error,
        ..FakeQueryArgs::default()
    });
    let activation = Activation::new(ActivationDeps {
        state,
        code: code.clone(),
        query_args: query.clone(),
    });
    World {
        _site: site,
        env,
        hooks,
        options,
        paused,
        code,
        query,
        activation,
    }
}

impl World {
    /// The option reads and writes and the plugin code calls, in order (the catalog's and requirements' filters
    /// left out).
    fn trail(&self) -> Vec<String> {
        self.hooks
            .log
            .borrow()
            .iter()
            .filter(|e| {
                e.starts_with("get ")
                    || e.starts_with("update ")
                    || e.starts_with("get_network ")
                    || e.starts_with("update_network ")
                    || e.starts_with("code ")
                    || e.starts_with("action ")
            })
            .cloned()
            .collect()
    }

    fn writes(&self) -> Vec<String> {
        self.trail()
            .into_iter()
            .filter(|e| e.starts_with("update"))
            .collect()
    }

    fn actions(&self) -> Vec<(String, Vec<HookValue>)> {
        self.hooks.fired.borrow().clone()
    }
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn php_list(items: &[&str]) -> PhpValue {
    from_hook_value(&list(items)).unwrap()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_owned()).collect()
}

fn failure(kind: CodeFailureKind) -> CodeFailure {
    CodeFailure {
        kind,
        message: "Allowed memory size exhausted".to_owned(),
        exception: None,
    }
}

/// A throw, coded as the driving ports report it.
fn thrown(w: &World, result: Result<(), ActivationError>) -> PluginError {
    match result {
        Err(ActivationError::Thrown(e)) => w.activation.plugin_error(&e),
        other => panic!("expected a throw, got {other:?}"),
    }
}

/// A `WP_Error` object the activation returned, read back.
fn refused(result: Result<(), ActivationError>) -> PluginError {
    let object = wp_object(result);
    FakeWpErrors::default()
        .wp_error(&object)
        .expect("a WP_Error object")
}

/// The `wp_error_added` and `is_wp_error_instance` actions (with the code they carry), and the plugin code's
/// captures, in order.
fn error_trail(w: &World) -> Vec<String> {
    let mut fired = w.hooks.fired.borrow().clone().into_iter();
    w.hooks
        .log
        .borrow()
        .iter()
        .filter_map(|e| match e.as_str() {
            "action wp_error_added" => {
                let (_, args) = fired.find(|(h, _)| h == "wp_error_added").unwrap();
                Some(format!("build {}", common::text(&args[0])))
            }
            "action is_wp_error_instance" => {
                let (_, args) = fired.find(|(h, _)| h == "is_wp_error_instance").unwrap();
                let code = FakeWpErrors::default()
                    .wp_error(&args[0])
                    .map(|e| e.code)
                    .unwrap_or_default();
                Some(format!("check {code}"))
            }
            "code start_capture" => Some("start_capture".to_owned()),
            _ => None,
        })
        .collect()
}

fn wp_object(result: Result<(), ActivationError>) -> HookValue {
    match result {
        Err(ActivationError::WpError(object)) => object,
        other => panic!("expected a WP_Error object, got {other:?}"),
    }
}

fn built(object: &HookValue) -> FakeBuiltWpError {
    match object {
        HookValue::Opaque(o) => o
            .downcast_ref::<FakeBuiltWpError>()
            .expect("a built WP_Error")
            .clone(),
        other => panic!("expected an object, got {other:?}"),
    }
}

fn code_failure(result: Result<(), ActivationError>) -> CodeFailure {
    match result {
        Err(ActivationError::Code(f)) => f,
        other => panic!("expected a code failure, got {other:?}"),
    }
}

// ---------------------------------------------------------------------------------------------------------------
// activate_plugin()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn activate_runs_the_plugin_fires_its_hooks_and_writes_the_sorted_list() {
    let w = world(Setup {
        site: vec![(
            "active_plugins",
            list(&["zed/zed.php", "akismet/akismet.php"]),
        )],
        ..Setup::default()
    });
    w.activation
        .activate(" hello/hello.php ", "", false, false)
        .unwrap();

    assert_eq!(
        w.trail(),
        [
            "get active_plugins",
            "code start_capture",
            "code scrape:hello/hello.php",
            "code fire:activate_plugin",
            "code fire:activate_hello/hello.php",
            "get active_plugins",
            "update active_plugins",
            "code fire:activated_plugin",
            "code finish_capture",
        ]
    );
    assert_eq!(
        w.code.fired(),
        [
            (
                "activate_plugin".to_owned(),
                vec![s("hello/hello.php"), PhpValue::Bool(false)]
            ),
            (
                "activate_hello/hello.php".to_owned(),
                vec![PhpValue::Bool(false)]
            ),
            (
                "activated_plugin".to_owned(),
                vec![s("hello/hello.php"), PhpValue::Bool(false)]
            ),
        ]
    );
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        php_list(&["akismet/akismet.php", "hello/hello.php", "zed/zed.php"])
    );
    // The requirements were checked, through their filter.
    assert_eq!(w.hooks.applied("validate_plugin_requirements"), 1);
    // No redirect was asked for.
    assert!(w.env.redirects.borrow().is_empty());
    assert!(!w.env.network_request.get());
}

#[test]
fn activate_silently_fires_no_hook() {
    let w = world(Setup::default());
    w.activation
        .activate("hello/hello.php", "", false, true)
        .unwrap();
    assert!(w.code.fired().is_empty());
    assert_eq!(
        w.code.calls(),
        ["start_capture", "scrape:hello/hello.php", "finish_capture"]
    );
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        php_list(&["hello/hello.php"])
    );
}

#[test]
fn activate_skips_an_active_plugin() {
    let w = world(Setup {
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        ..Setup::default()
    });
    w.activation
        .activate(
            "hello/hello.php",
            "http://example.org/wp-admin/plugins.php",
            false,
            false,
        )
        .unwrap();
    assert!(w.code.calls().is_empty());
    assert!(w.writes().is_empty());
    assert!(w.env.redirects.borrow().is_empty());
}

#[test]
fn activate_redirects_to_the_error_screen_first() {
    let w = world(Setup::default());
    w.activation
        .activate(
            "hello/hello.php",
            "http://example.org/wp-admin/plugins.php?error=true",
            false,
            false,
        )
        .unwrap();
    assert_eq!(
        *w.env.redirects.borrow(),
        [(
            "http://example.org/wp-admin/plugins.php?error=true".to_owned(),
            "plugin-activation-error_hello/hello.php".to_owned()
        )]
    );

    // `empty( '0' )` is true.
    let w = world(Setup::default());
    w.activation
        .activate("hello/hello.php", "0", false, false)
        .unwrap();
    assert!(w.env.redirects.borrow().is_empty());
}

#[test]
fn activate_network_wide_stores_the_time() {
    let w = world(Setup {
        multisite: true,
        network: vec![("active_sitewide_plugins", map(&[("dep/dep.php", 5)]))],
        ..Setup::default()
    });
    w.activation
        .activate("hello/hello.php", "", true, false)
        .unwrap();

    assert!(w.env.network_request.get());
    assert_eq!(
        w.trail(),
        [
            "get_network active_sitewide_plugins (default)",
            "code start_capture",
            "code scrape:hello/hello.php",
            "code fire:activate_plugin",
            "code fire:activate_hello/hello.php",
            "get_network active_sitewide_plugins (default)",
            "update_network active_sitewide_plugins",
            "code fire:activated_plugin",
            "code finish_capture",
        ]
    );
    assert_eq!(
        w.options.network("active_sitewide_plugins").unwrap(),
        from_hook_value(&map(&[("dep/dep.php", 5), ("hello/hello.php", NOW)])).unwrap()
    );
    assert_eq!(
        w.code.fired()[0].1,
        [s("hello/hello.php"), PhpValue::Bool(true)]
    );
    assert!(w.options.site("active_plugins").is_none());
}

#[test]
fn activate_makes_a_network_only_plugin_network_wide_on_multisite() {
    let w = world(Setup {
        multisite: true,
        ..Setup::default()
    });
    w.activation
        .activate("net/net.php", "", false, false)
        .unwrap();
    assert!(w.env.network_request.get());
    assert_eq!(
        w.code.fired()[1],
        (
            "activate_net/net.php".to_owned(),
            vec![PhpValue::Bool(true)]
        )
    );
    assert_eq!(
        w.options.network("active_sitewide_plugins").unwrap(),
        from_hook_value(&map(&[("net/net.php", NOW)])).unwrap()
    );
    assert_eq!(w.writes(), ["update_network active_sitewide_plugins"]);
}

#[test]
fn activate_network_wide_on_a_single_site_checks_the_site_list_and_writes_the_network_map() {
    // RC2 reads active_plugins (not multisite), tests it with isset(), then writes active_sitewide_plugins.
    let w = world(Setup {
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        ..Setup::default()
    });
    w.activation
        .activate("hello/hello.php", "", true, true)
        .unwrap();
    assert!(!w.env.network_request.get());
    assert_eq!(
        w.trail(),
        [
            "get active_plugins",
            "code start_capture",
            "code scrape:hello/hello.php",
            "get_network active_sitewide_plugins (default)",
            "update_network active_sitewide_plugins",
            "code finish_capture",
        ]
    );
}

#[test]
fn activate_stops_at_a_fatal_scrape_without_writing_or_closing_the_capture() {
    let w = world(Setup {
        output: b"partial".to_vec(),
        scrape_failures: vec![(
            "hello/hello.php".to_owned(),
            failure(CodeFailureKind::Fatal),
        )],
        ..Setup::default()
    });
    let f = code_failure(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(f.kind, CodeFailureKind::Fatal);
    assert_eq!(f.message, "Allowed memory size exhausted");
    assert!(w.writes().is_empty());
    assert_eq!(w.code.calls(), ["start_capture", "scrape:hello/hello.php"]);
}

#[test]
fn activate_stops_at_a_throwing_activation_hook() {
    let w = world(Setup {
        fire_failures: vec![(
            "activate_hello/hello.php".to_owned(),
            failure(CodeFailureKind::Exception),
        )],
        ..Setup::default()
    });
    let f = code_failure(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(f.kind, CodeFailureKind::Exception);
    assert!(w.writes().is_empty());
    assert!(!w.code.calls().contains(&"finish_capture".to_owned()));
    assert!(!w.code.calls().contains(&"fire:activated_plugin".to_owned()));
}

#[test]
fn activate_stops_at_an_exit_in_activated_plugin_after_the_write() {
    let w = world(Setup {
        fire_failures: vec![(
            "activated_plugin".to_owned(),
            failure(CodeFailureKind::Exit),
        )],
        ..Setup::default()
    });
    let f = code_failure(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(f.kind, CodeFailureKind::Exit);
    // The option was written before activated_plugin, as in RC2.
    assert_eq!(w.writes(), ["update active_plugins"]);
    assert!(!w.code.calls().contains(&"finish_capture".to_owned()));
}

#[test]
fn activate_reports_unexpected_output_bytes_exactly() {
    let w = world(Setup {
        output: vec![0xff, b'x'],
        ..Setup::default()
    });
    let e = refused(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(e.data, PhpValue::Str(vec![0xff, b'x']));
}

#[test]
fn activate_reports_unexpected_output_after_writing() {
    let w = world(Setup {
        output: b"x".to_vec(),
        ..Setup::default()
    });
    let e = refused(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(
        e,
        PluginError {
            code: "unexpected_output".to_owned(),
            message: "The plugin generated unexpected output.".to_owned(),
            data: s("x"),
        }
    );
    assert_eq!(w.writes(), ["update active_plugins"]);
    assert_eq!(
        w.code
            .calls()
            .iter()
            .filter(|c| *c == "finish_capture")
            .count(),
        1
    );
}

#[test]
fn activate_returns_validation_and_requirement_errors_before_running_anything() {
    let w = world(Setup::default());
    let e = refused(
        w.activation
            .activate("missing/missing.php", "", false, false),
    );
    assert_eq!(e.code, "plugin_not_found");
    let e = refused(w.activation.activate("old/old.php", "", false, false));
    assert_eq!(e.code, "plugin_php_incompatible");
    assert!(w.code.calls().is_empty());
    assert!(w.writes().is_empty());
}

#[test]
fn activate_returns_an_option_hook_throw() {
    let w = world(Setup::default());
    w.hooks
        .throw_on("option_active_plugins", Thrown { error: false }, "boom");
    let e = thrown(
        &w,
        w.activation.activate("hello/hello.php", "", false, false),
    );
    assert_eq!(e.code, PHP_EXCEPTION_CODE);
    assert_eq!(e.message, "boom");
    assert!(w.code.calls().is_empty());
}

#[test]
fn activate_refuses_a_site_list_that_is_not_an_array_as_in_array_does() {
    let w = world(Setup {
        site: vec![("active_plugins", HookValue::Str("oops".to_owned()))],
        ..Setup::default()
    });
    let e = thrown(
        &w,
        w.activation.activate("hello/hello.php", "", false, false),
    );
    assert_eq!(
        e.message,
        "in_array(): Argument #2 ($haystack) must be of type array, string given"
    );
    assert!(w.code.calls().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// activate_plugins()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn activate_many_collects_errors_under_plugins_invalid() {
    let w = world(Setup::default());
    let outer = wp_object(w.activation.activate_many(
        &strings(&["missing/missing.php", "hello/hello.php", "old/old.php"]),
        "",
        false,
        false,
    ));
    let outer = built(&outer);
    assert_eq!(outer.code, "plugins_invalid");
    assert_eq!(outer.message, "One of the plugins is invalid.");
    let Some(HookValue::Array(errors)) = &outer.data else {
        panic!("data is the errors array: {:?}", outer.data);
    };
    let keys: Vec<_> = errors.iter().map(|(k, _)| k.clone()).collect();
    assert_eq!(
        keys,
        [
            Key::Str("missing/missing.php".to_owned()),
            Key::Str("old/old.php".to_owned())
        ]
    );
    let first = built(&errors[0].1);
    assert_eq!(first.code, "plugin_not_found");
    assert_eq!(first.message, "Plugin file does not exist.");
    // A two-argument WP_Error: no data.
    assert!(first.data.is_none());
    assert_eq!(built(&errors[1].1).code, "plugin_php_incompatible");
    // The valid one was still activated.
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        php_list(&["hello/hello.php"])
    );
}

#[test]
fn activate_many_builds_each_wp_error_in_its_plugins_turn() {
    let w = world(Setup::default());
    let _ = w.activation.activate_many(
        &strings(&[
            "missing/missing.php",
            "hello/hello.php",
            "missing/missing.php",
        ]),
        "",
        false,
        false,
    );
    let trail: Vec<_> = w
        .trail()
        .into_iter()
        .filter(|e| e == "action wp_error_added" || e.starts_with("code start_capture"))
        .collect();
    // The first error is built before hello's turn, the repeat (a second WP_Error, as RC2 makes one per call)
    // after it, and plugins_invalid last.
    assert_eq!(
        trail,
        [
            "action wp_error_added",
            "code start_capture",
            "action wp_error_added",
            "action wp_error_added",
        ]
    );
    let codes: Vec<_> = w
        .actions()
        .into_iter()
        .filter(|(h, _)| h == "wp_error_added")
        .map(|(_, a)| a[0].clone())
        .collect();
    assert_eq!(
        codes,
        [
            HookValue::Str("plugin_not_found".to_owned()),
            HookValue::Str("plugin_not_found".to_owned()),
            HookValue::Str("plugins_invalid".to_owned()),
        ]
    );
}

#[test]
fn a_filter_wp_error_is_returned_as_the_same_object() {
    let w = world(Setup::default());
    let object: Rc<dyn std::any::Any> = Rc::new(FakeWpError(PluginError {
        code: "too_old".to_owned(),
        message: "No.".to_owned(),
        data: PhpValue::Null,
    }));
    let returned = object.clone();
    w.hooks.on("validate_plugin_requirements", move |_, _| {
        HookValue::Opaque(returned.clone())
    });

    let HookValue::Opaque(got) =
        wp_object(w.activation.activate("hello/hello.php", "", false, false))
    else {
        panic!("an object");
    };
    assert!(Rc::ptr_eq(&got, &object));

    let outer =
        wp_object(
            w.activation
                .activate_many(&strings(&["hello/hello.php"]), "", false, false),
        );
    let Some(HookValue::Array(errors)) = &built(&outer).data else {
        panic!("errors");
    };
    let HookValue::Opaque(inner) = &errors[0].1 else {
        panic!("an object");
    };
    assert!(Rc::ptr_eq(inner, &object));
    // Only plugins_invalid was built: the filter's object is not rebuilt.
    assert_eq!(
        w.actions()
            .iter()
            .filter(|(h, _)| h == "wp_error_added")
            .count(),
        1
    );
    assert!(w.code.calls().is_empty());
}

#[test]
fn activate_many_returns_a_wp_error_added_throw() {
    let w = world(Setup::default());
    w.hooks
        .throw_on("wp_error_added", Thrown { error: false }, "added");
    let e = thrown(
        &w,
        w.activation.activate_many(
            &strings(&["missing/missing.php", "hello/hello.php"]),
            "",
            false,
            false,
        ),
    );
    assert_eq!(e.code, PHP_EXCEPTION_CODE);
    assert_eq!(e.message, "added");
    // It stopped at once: hello never ran.
    assert!(w.code.calls().is_empty());
}

#[test]
fn activate_many_succeeds_with_no_error() {
    let w = world(Setup::default());
    w.activation
        .activate_many(
            &strings(&["hello/hello.php", "dep/dep.php"]),
            "",
            false,
            false,
        )
        .unwrap();
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        php_list(&["dep/dep.php", "hello/hello.php"])
    );
    assert_eq!(w.writes().len(), 2);
    assert!(w.query.calls.borrow().is_empty());
}

#[test]
fn activate_many_adds_each_plugin_to_the_redirect() {
    let w = world(Setup::default());
    w.activation
        .activate_many(
            &strings(&["hello/hello.php", "dep/dep.php"]),
            "R",
            false,
            false,
        )
        .unwrap();
    assert_eq!(
        *w.query.calls.borrow(),
        [
            (
                "plugin".to_owned(),
                "hello/hello.php".to_owned(),
                "R".to_owned()
            ),
            (
                "plugin".to_owned(),
                "dep/dep.php".to_owned(),
                "R&plugin=hello/hello.php".to_owned()
            ),
        ]
    );
    assert_eq!(
        *w.env.redirects.borrow(),
        [
            (
                "R&plugin=hello/hello.php".to_owned(),
                "plugin-activation-error_hello/hello.php".to_owned()
            ),
            (
                "R&plugin=hello/hello.php&plugin=dep/dep.php".to_owned(),
                "plugin-activation-error_dep/dep.php".to_owned()
            ),
        ]
    );
}

#[test]
fn activate_many_stops_at_a_code_failure() {
    let w = world(Setup {
        scrape_failures: vec![(
            "hello/hello.php".to_owned(),
            failure(CodeFailureKind::Error),
        )],
        ..Setup::default()
    });
    let f = code_failure(w.activation.activate_many(
        &strings(&["hello/hello.php", "dep/dep.php"]),
        "",
        false,
        false,
    ));
    assert_eq!(f.kind, CodeFailureKind::Error);
    assert!(!w.code.calls().contains(&"scrape:dep/dep.php".to_owned()));
    assert!(w.writes().is_empty());
}

#[test]
fn activate_many_stops_at_a_throw() {
    let w = world(Setup::default());
    w.hooks
        .throw_on("option_active_plugins", Thrown { error: true }, "bad");
    let e = thrown(
        &w,
        w.activation.activate_many(
            &strings(&["hello/hello.php", "dep/dep.php"]),
            "",
            false,
            false,
        ),
    );
    assert_eq!(e.code, speedyspec_wp_plugins_contracts::PHP_ERROR_CODE);
    assert_eq!(e.message, "bad");
}

// ---------------------------------------------------------------------------------------------------------------
// deactivate_plugins()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn deactivate_fires_its_hooks_and_writes_once() {
    let w = world(Setup {
        site: vec![(
            "active_plugins",
            list(&["dep/dep.php", "hello/hello.php", "zed/zed.php"]),
        )],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php", " dep/dep.php "]), false, None)
        .unwrap();
    let actions: Vec<_> = w
        .actions()
        .into_iter()
        .map(|(h, a)| {
            (
                h,
                a.into_iter()
                    .map(|v| from_hook_value(&v).unwrap())
                    .collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(
        actions,
        [
            (
                "deactivate_plugin".to_owned(),
                vec![s("hello/hello.php"), PhpValue::Bool(false)]
            ),
            (
                "deactivate_hello/hello.php".to_owned(),
                vec![PhpValue::Bool(false)]
            ),
            (
                "deactivated_plugin".to_owned(),
                vec![s("hello/hello.php"), PhpValue::Bool(false)]
            ),
            (
                "deactivate_plugin".to_owned(),
                vec![s("dep/dep.php"), PhpValue::Bool(false)]
            ),
            (
                "deactivate_dep/dep.php".to_owned(),
                vec![PhpValue::Bool(false)]
            ),
            (
                "deactivated_plugin".to_owned(),
                vec![s("dep/dep.php"), PhpValue::Bool(false)]
            ),
        ]
    );
    assert_eq!(w.writes(), ["update active_plugins"]);
    // unset() keeps the remaining key.
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        PhpValue::Array(vec![(PhpKey::Int(2), s("zed/zed.php"))])
    );
}

#[test]
fn deactivate_silently_fires_nothing() {
    let w = world(Setup {
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), true, None)
        .unwrap();
    assert!(w.actions().is_empty());
    assert_eq!(w.writes(), ["update active_plugins"]);
}

#[test]
fn deactivate_skips_an_inactive_plugin() {
    let w = world(Setup::default());
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, None)
        .unwrap();
    assert!(w.actions().is_empty());
    assert!(w.writes().is_empty());
}

#[test]
fn deactivate_clears_the_paused_entry_only_in_recovery_mode() {
    let paused = || Some(vec![("hello".to_owned(), s("fatal"))]);
    let w = world(Setup {
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        recovery_mode: true,
        paused: paused(),
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, None)
        .unwrap();
    assert_eq!(*w.paused.paused.borrow(), Some(vec![]));

    let w = world(Setup {
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        recovery_mode: false,
        paused: paused(),
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, None)
        .unwrap();
    assert_eq!(*w.paused.paused.borrow(), paused());
}

#[test]
fn deactivate_removes_a_network_plugin_from_the_map() {
    let w = world(Setup {
        multisite: true,
        network: vec![(
            "active_sitewide_plugins",
            map(&[("hello/hello.php", 1), ("dep/dep.php", 2)]),
        )],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, None)
        .unwrap();
    assert_eq!(
        from_hook_value(&w.actions()[0].1[1]).unwrap(),
        PhpValue::Bool(true)
    );
    assert_eq!(w.writes(), ["update_network active_sitewide_plugins"]);
    assert_eq!(
        w.options.network("active_sitewide_plugins").unwrap(),
        from_hook_value(&map(&[("dep/dep.php", 2)])).unwrap()
    );
}

#[test]
fn deactivate_for_the_site_only_leaves_the_network_map() {
    let w = world(Setup {
        multisite: true,
        network: vec![("active_sitewide_plugins", map(&[("hello/hello.php", 1)]))],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, Some(false))
        .unwrap();
    // $network_deactivating is false when $network_wide is false.
    assert_eq!(
        from_hook_value(&w.actions()[0].1[1]).unwrap(),
        PhpValue::Bool(false)
    );
    assert_eq!(w.actions().len(), 3);
    assert!(w.writes().is_empty());
}

#[test]
fn deactivate_network_wide_skips_a_site_plugin_after_deactivate_plugin() {
    // RC2 fires deactivate_plugin, then `continue`s past the rest for a plugin that is not network active.
    let w = world(Setup {
        multisite: true,
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, Some(true))
        .unwrap();
    let hooks: Vec<_> = w.actions().into_iter().map(|(h, _)| h).collect();
    assert_eq!(hooks, ["deactivate_plugin"]);
    assert!(w.writes().is_empty());
}

#[test]
fn deactivate_returns_a_hook_throw() {
    let w = world(Setup {
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        ..Setup::default()
    });
    w.hooks
        .throw_on("deactivate_plugin", Thrown { error: false }, "nope");
    let e = w
        .activation
        .deactivate(&strings(&["hello/hello.php"]), false, None)
        .unwrap_err();
    assert_eq!(e.code, PHP_EXCEPTION_CODE);
    assert_eq!(e.message, "nope");
    assert!(w.writes().is_empty());
}

// ---------------------------------------------------------------------------------------------------------------
// validate_active_plugins()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn validate_active_deactivates_silently_through_deactivate() {
    let w = world(Setup {
        site: vec![(
            "active_plugins",
            list(&["hello/hello.php", "gone/gone.php"]),
        )],
        ..Setup::default()
    });
    let invalid = w.activation.validate_active().unwrap();
    assert_eq!(invalid.len(), 1);
    assert_eq!(invalid[0].0, "gone/gone.php");
    assert_eq!(invalid[0].1.code, "plugin_not_found");
    // Silent: no deactivation action, only the WP_Error's own.
    let hooks: Vec<_> = w.actions().into_iter().map(|(h, _)| h).collect();
    assert_eq!(hooks, ["wp_error_added", "is_wp_error_instance"]);
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        php_list(&["hello/hello.php"])
    );
}

// ---------------------------------------------------------------------------------------------------------------
// resume_plugin()
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn resume_clears_the_paused_entry() {
    let w = world(Setup {
        recovery_mode: true,
        paused: Some(vec![("hello".to_owned(), s("fatal"))]),
        ..Setup::default()
    });
    w.activation.resume("hello/hello.php", "").unwrap();
    assert_eq!(*w.paused.paused.borrow(), Some(vec![]));
    assert!(w.code.calls().is_empty());
}

#[test]
fn resume_scrapes_first_when_redirecting() {
    let w = world(Setup {
        recovery_mode: true,
        output: b"noise".to_vec(),
        paused: Some(vec![("hello".to_owned(), s("fatal"))]),
        ..Setup::default()
    });
    w.activation.resume("hello/hello.php", "R").unwrap();
    assert_eq!(
        *w.env.redirects.borrow(),
        [(
            "R".to_owned(),
            "plugin-resume-error_hello/hello.php".to_owned()
        )]
    );
    assert_eq!(
        w.code.calls(),
        ["start_capture", "scrape:hello/hello.php", "discard_capture"]
    );
    // ob_clean() keeps the capture open: it is never finished.
    assert!(!w.code.calls().contains(&"finish_capture".to_owned()));
}

#[test]
fn resume_stops_at_a_fatal_scrape() {
    let paused = Some(vec![("hello".to_owned(), s("fatal"))]);
    let w = world(Setup {
        recovery_mode: true,
        paused: paused.clone(),
        scrape_failures: vec![(
            "hello/hello.php".to_owned(),
            failure(CodeFailureKind::Fatal),
        )],
        ..Setup::default()
    });
    let f = code_failure(w.activation.resume("hello/hello.php", "R"));
    assert_eq!(f.kind, CodeFailureKind::Fatal);
    assert_eq!(*w.paused.paused.borrow(), paused);
    assert_eq!(w.code.calls(), ["start_capture", "scrape:hello/hello.php"]);
}

#[test]
fn resume_reports_could_not_resume_outside_recovery_mode() {
    let w = world(Setup::default());
    let e = refused(w.activation.resume("hello/hello.php", ""));
    assert_eq!(
        e,
        PluginError {
            code: "could_not_resume_plugin".to_owned(),
            message: "Could not resume the plugin.".to_owned(),
            data: PhpValue::Null,
        }
    );
}

#[test]
fn resume_returns_a_delete_throw() {
    let storage = PluginError {
        code: PHP_EXCEPTION_CODE.to_owned(),
        message: "storage".to_owned(),
        data: PhpValue::Null,
    };
    let w = world(Setup {
        recovery_mode: true,
        delete_error: Some(storage.clone()),
        ..Setup::default()
    });
    assert_eq!(
        thrown(&w, w.activation.resume("hello/hello.php", "")),
        storage
    );
}

// ---------------------------------------------------------------------------------------------------------------
// ActiveList additions.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn the_site_list_appends_and_sorts_as_php_sort_does() {
    let mut site = SiteList::new(PhpValue::Array(vec![
        (PhpKey::Int(3), s("b.php")),
        (PhpKey::Int(7), s("10")),
        (PhpKey::Int(9), s("9")),
        (PhpKey::Int(1), PhpValue::Int(5)),
    ]));
    site.add(b"a.php", NOW).unwrap();
    // PHP 8.5: sort( array( 'b.php', '10', '9', 5, 'a.php' ) ).
    assert_eq!(
        site.value(),
        &PhpValue::Array(vec![
            (PhpKey::Int(0), PhpValue::Int(5)),
            (PhpKey::Int(1), s("9")),
            (PhpKey::Int(2), s("10")),
            (PhpKey::Int(3), s("a.php")),
            (PhpKey::Int(4), s("b.php")),
        ])
    );

    let mut null = SiteList::new(PhpValue::Bool(false));
    null.add(b"a.php", NOW).unwrap();
    assert_eq!(null.value(), &php_list(&["a.php"]));

    for (value, message) in [
        (s(""), "[] operator not supported for strings"),
        (PhpValue::Int(1), "Cannot use a scalar value as an array"),
    ] {
        let mut bad = SiteList::new(value);
        assert_eq!(bad.add(b"a.php", NOW).unwrap_err().to_string(), message);
    }

    // in_array() needs an array.
    assert_eq!(
        SiteList::new(PhpValue::Null)
            .contains(b"a.php")
            .unwrap_err()
            .to_string(),
        "in_array(): Argument #2 ($haystack) must be of type array, null given"
    );
}

#[test]
fn the_network_map_stores_the_time_in_place() {
    let mut network =
        NetworkMap::new(from_hook_value(&map(&[("a.php", 1), ("b.php", 2)])).unwrap());
    network.add(b"a.php", NOW).unwrap();
    network.add(b"c.php", NOW).unwrap();
    assert_eq!(
        network.value(),
        &from_hook_value(&map(&[("a.php", NOW), ("b.php", 2), ("c.php", NOW)])).unwrap()
    );

    let mut null = NetworkMap::new(PhpValue::Null);
    null.add(b"a.php", NOW).unwrap();
    assert_eq!(
        null.value(),
        &from_hook_value(&map(&[("a.php", NOW)])).unwrap()
    );

    for (value, message) in [
        (s("abc"), "Cannot access offset of type string on string"),
        (
            PhpValue::Bool(true),
            "Cannot use a scalar value as an array",
        ),
    ] {
        let mut bad = NetworkMap::new(value);
        assert_eq!(bad.add(b"a.php", NOW).unwrap_err().to_string(), message);
    }
}

#[test]
fn deactivate_on_multisite_writes_the_site_list_then_the_network_map() {
    let w = world(Setup {
        multisite: true,
        site: vec![("active_plugins", list(&["hello/hello.php"]))],
        network: vec![("active_sitewide_plugins", map(&[("hello/hello.php", 1)]))],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php"]), false, None)
        .unwrap();
    assert_eq!(
        w.trail(),
        [
            "get_network active_sitewide_plugins (default)",
            "get active_plugins",
            // is_plugin_active(): the site list has it.
            "get active_plugins",
            // $network_deactivating.
            "get_network active_sitewide_plugins",
            "action deactivate_plugin",
            "get_network active_sitewide_plugins",
            "action deactivate_hello/hello.php",
            "action deactivated_plugin",
            "update active_plugins",
            "update_network active_sitewide_plugins",
        ]
    );
    assert_eq!(
        w.options.site("active_plugins").unwrap(),
        PhpValue::Array(vec![])
    );
    assert_eq!(
        w.options.network("active_sitewide_plugins").unwrap(),
        PhpValue::Array(vec![])
    );
}

#[test]
fn deactivate_reads_and_fires_in_rc2_order_on_a_single_site() {
    let w = world(Setup {
        site: vec![("active_plugins", list(&["dep/dep.php", "hello/hello.php"]))],
        ..Setup::default()
    });
    w.activation
        .deactivate(&strings(&["hello/hello.php", "dep/dep.php"]), false, None)
        .unwrap();
    assert_eq!(
        w.trail(),
        [
            "get active_plugins",
            "get active_plugins",
            "action deactivate_plugin",
            "action deactivate_hello/hello.php",
            "action deactivated_plugin",
            "get active_plugins",
            "action deactivate_plugin",
            "action deactivate_dep/dep.php",
            "action deactivated_plugin",
            "update active_plugins",
        ]
    );
}

#[test]
fn activate_network_wide_skips_the_network_only_check() {
    // RC2's `$network_wide || is_network_only_plugin()` short-circuits: no get_plugin_data() before the read.
    let w = world(Setup {
        multisite: true,
        ..Setup::default()
    });
    w.activation
        .activate("hello/hello.php", "", true, true)
        .unwrap();
    assert_eq!(
        w.hooks.log.borrow()[0],
        "get_network active_sitewide_plugins (default)"
    );

    let w = world(Setup {
        multisite: true,
        ..Setup::default()
    });
    w.activation
        .activate("hello/hello.php", "", false, true)
        .unwrap();
    // Not network-wide: is_network_only_plugin() reads the header first.
    assert_eq!(w.hooks.log.borrow()[0], "extra_plugin_headers");
}

#[test]
fn the_site_list_sorts_a_non_transitive_list_as_zend_sort_does() {
    // PHP 8.5's sort() over a list where numeric and non-numeric strings compare in a cycle.
    let input: Vec<&str> = vec![
        "0", "5x", "p9", "21", "3x", "p3", "19", "1x", "p10", "17", "16x", "p4", "15", "14x",
        "p11", "13", "12x", "p5", "11", "10x", "p12", "9", "8x", "p6", "7", "6x", "p0", "5", "4x",
        "p7", "3", "2x", "p1", "1", "0x", "p8", "22", "15x", "p2", "20",
    ];
    let mut site = SiteList::new(php_list(&input));
    site.add(b"5", NOW).unwrap();
    assert_eq!(
        site.value(),
        &php_list(&[
            "0", "0x", "1", "10x", "12x", "14x", "15x", "16x", "1x", "2x", "3", "3x", "4x", "5",
            "5", "7", "9", "11", "13", "15", "17", "19", "20", "21", "22", "5x", "6x", "8x", "p0",
            "p1", "p10", "p11", "p12", "p2", "p3", "p4", "p5", "p6", "p7", "p8", "p9",
        ])
    );

    let mut small = SiteList::new(php_list(&["1a", "10", "9", "a.php"]));
    small.add(b"2b", NOW).unwrap();
    assert_eq!(small.value(), &php_list(&["9", "10", "1a", "2b", "a.php"]));
}

// ---------------------------------------------------------------------------------------------------------------
// is_wp_error() and new WP_Error(), in RC2's order.
// ---------------------------------------------------------------------------------------------------------------

#[test]
fn activate_builds_then_checks_a_validation_error() {
    // validate_plugin() constructs it; activate_plugin() line 659 tests it.
    let w = world(Setup::default());
    let e = refused(
        w.activation
            .activate("missing/missing.php", "", false, false),
    );
    assert_eq!(e.code, "plugin_not_found");
    assert_eq!(
        error_trail(&w),
        ["build plugin_not_found", "check plugin_not_found"]
    );
}

#[test]
fn activate_builds_then_checks_a_requirement_error() {
    // validate_plugin_requirements() constructs it; line 664 tests it.
    let w = world(Setup::default());
    let e = refused(w.activation.activate("old/old.php", "", false, false));
    assert_eq!(e.code, "plugin_php_incompatible");
    assert_eq!(
        error_trail(&w),
        [
            "build plugin_php_incompatible",
            "check plugin_php_incompatible"
        ]
    );
}

#[test]
fn activate_checks_the_filters_wp_error_once_without_building() {
    let w = world(Setup::default());
    w.hooks.on("validate_plugin_requirements", |_, _| {
        HookValue::Opaque(Rc::new(FakeWpError(PluginError {
            code: "too_old".to_owned(),
            message: "No.".to_owned(),
            data: PhpValue::Null,
        })))
    });
    refused(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(error_trail(&w), ["check too_old"]);
}

#[test]
fn activate_ignores_a_filter_object_that_is_not_a_wp_error() {
    let w = world(Setup::default());
    w.hooks.on("validate_plugin_requirements", |_, _| {
        HookValue::Opaque(Rc::new(42_u8))
    });
    w.activation
        .activate("hello/hello.php", "", false, true)
        .unwrap();
    assert_eq!(error_trail(&w), ["start_capture"]);
}

#[test]
fn activate_builds_unexpected_output_at_the_return_without_a_check() {
    let w = world(Setup {
        output: b"x".to_vec(),
        ..Setup::default()
    });
    refused(w.activation.activate("hello/hello.php", "", false, false));
    assert_eq!(
        error_trail(&w),
        ["start_capture", "build unexpected_output"]
    );
}

#[test]
fn activate_many_checks_each_refusal_twice() {
    // Each refusal: built in validate_plugin(), checked at line 659, checked again at line 886. unexpected_output is
    // built at line 742 and checked only at 886. plugins_invalid is built last, with no check.
    let w = world(Setup {
        output: b"x".to_vec(),
        ..Setup::default()
    });
    let _ = w.activation.activate_many(
        &strings(&["missing/missing.php", "hello/hello.php", "old/old.php"]),
        "",
        false,
        false,
    );
    assert_eq!(
        error_trail(&w),
        [
            "build plugin_not_found",
            "check plugin_not_found",
            "check plugin_not_found",
            "start_capture",
            "build unexpected_output",
            "check unexpected_output",
            "build plugin_php_incompatible",
            "check plugin_php_incompatible",
            "check plugin_php_incompatible",
            "build plugins_invalid",
        ]
    );
}

#[test]
fn activate_many_checks_the_filters_wp_error_twice() {
    let w = world(Setup::default());
    w.hooks.on("validate_plugin_requirements", |_, _| {
        HookValue::Opaque(Rc::new(FakeWpError(PluginError {
            code: "too_old".to_owned(),
            message: "No.".to_owned(),
            data: PhpValue::Null,
        })))
    });
    let _ = w
        .activation
        .activate_many(&strings(&["hello/hello.php"]), "", false, false);
    assert_eq!(
        error_trail(&w),
        ["check too_old", "check too_old", "build plugins_invalid"]
    );
}

#[test]
fn activate_returns_an_is_wp_error_instance_throw() {
    let w = world(Setup::default());
    w.hooks
        .throw_on("is_wp_error_instance", Thrown { error: true }, "checked");
    let e = thrown(
        &w,
        w.activation
            .activate("missing/missing.php", "", false, false),
    );
    // The fake port codes every throw as an exception.
    assert_eq!(e.code, PHP_EXCEPTION_CODE);
    assert_eq!(e.message, "checked");
}

#[test]
fn resume_builds_could_not_resume_without_a_check() {
    let w = world(Setup::default());
    let e = refused(w.activation.resume("hello/hello.php", ""));
    assert_eq!(e.code, "could_not_resume_plugin");
    assert_eq!(error_trail(&w), ["build could_not_resume_plugin"]);
}

#[test]
fn validate_active_builds_and_checks_each_invalid_plugin_before_deactivating_it() {
    // validate_plugin() constructs it, line 1100 tests it, then deactivate_plugins( $plugin, true ) writes.
    let w = world(Setup {
        site: vec![(
            "active_plugins",
            list(&["gone/gone.php", "hello/hello.php"]),
        )],
        ..Setup::default()
    });
    w.activation.validate_active().unwrap();
    let trail: Vec<_> = w
        .trail()
        .into_iter()
        .filter(|e| e.starts_with("action ") || e.starts_with("update"))
        .collect();
    assert_eq!(
        trail,
        [
            "action wp_error_added",
            "action is_wp_error_instance",
            "update active_plugins",
        ]
    );
}
