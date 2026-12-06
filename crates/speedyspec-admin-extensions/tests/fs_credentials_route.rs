//! `GET ss-admin-api/v1/filesystem-credentials` (operation `ss-admin-api/filesystem-credentials`).

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteName};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, FILESYSTEM_CREDENTIALS, extensions_operations,
};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_filesystem_contracts::FsMethod;

use support::{ADMIN, FakeFilesystem, World, s};

struct Setup {
    world: Rc<World>,
    fs: Option<Rc<FakeFilesystem>>,
}

impl Setup {
    fn new(fs: bool) -> Setup {
        Setup {
            world: Rc::new(World::new()),
            fs: fs.then(|| Rc::new(FakeFilesystem::default())),
        }
    }

    fn call(&self, user: Option<u64>, context: Option<Value>) -> AdminReply {
        let world = self.world.clone();
        let fs = self.fs.clone();
        let factory: ExtensionPortsFactory = Rc::new(move || {
            let mut ports = world.ports();
            if let Some(fs) = &fs {
                ports.filesystem = Some(fs.clone());
            }
            ports
        });
        let operation = extensions_operations(factory)
            .into_iter()
            .find(|o| o.route.as_str() == FILESYSTEM_CREDENTIALS)
            .expect("the operation");
        assert_eq!(operation.spec.name.as_str(), FILESYSTEM_CREDENTIALS);
        let mut query = BTreeMap::new();
        if let Some(context) = context {
            query.insert("context".to_owned(), context);
        }
        let call = AdminCall {
            route: RouteName::new(FILESYSTEM_CREDENTIALS).unwrap(),
            method: RestMethod::Get,
            path_params: BTreeMap::new(),
            query,
            body: Value::Null,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        operation.handler.handle(&call).expect("an answer")
    }
}

fn code(reply: &AdminReply) -> Option<&Value> {
    reply.body.get("code")
}

#[test]
fn signed_out_is_401() {
    let setup = Setup::new(true);
    let reply = setup.call(None, Some(s("plugins")));
    assert_eq!(reply.status, 401);
    assert_eq!(code(&reply), Some(&s("rest_not_logged_in")));
    assert!(setup.world.hooks.fired.borrow().is_empty());
}

#[test]
fn needs_one_of_three_caps_403_rest_forbidden() {
    let setup = Setup::new(true);
    let reply = setup.call(Some(1), Some(s("plugins")));
    assert_eq!(reply.status, 403);
    assert_eq!(code(&reply), Some(&s("rest_forbidden")));
    assert_eq!(
        reply.body.get("message"),
        Some(&s("Sorry, you are not allowed to do that."))
    );
    assert_eq!(
        *setup.world.identity.asked.borrow(),
        vec![
            (Some(1), "install_plugins".to_owned()),
            (Some(1), "update_plugins".to_owned()),
            (Some(1), "delete_plugins".to_owned()),
        ]
    );
    assert!(setup.world.hooks.fired.borrow().is_empty());

    for cap in ["install_plugins", "update_plugins", "delete_plugins"] {
        let setup = Setup::new(true);
        setup.world.identity.grant(1, cap);
        assert_eq!(setup.call(Some(1), Some(s("plugins"))).status, 200, "{cap}");
        // A plugin capability does not open the themes' form.
        assert_eq!(setup.call(Some(1), Some(s("themes"))).status, 403, "{cap}");
    }
    for cap in ["install_themes", "update_themes", "delete_themes"] {
        let setup = Setup::new(true);
        setup.world.identity.grant(1, cap);
        assert_eq!(setup.call(Some(1), Some(s("themes"))).status, 200, "{cap}");
    }
}

#[test]
fn the_context_is_checked_as_the_rest_server_does() {
    let setup = Setup::new(true);
    setup.world.identity.grant(1, "install_plugins");

    let missing = setup.call(Some(1), None);
    assert_eq!(missing.status, 400);
    assert_eq!(code(&missing), Some(&s("rest_missing_callback_param")));
    assert_eq!(
        missing.body.get("message"),
        Some(&s("Missing parameter(s): context"))
    );
    // A null is not set.
    assert_eq!(setup.call(Some(1), Some(Value::Null)).status, 400);

    let other = setup.call(Some(1), Some(s("network")));
    assert_eq!(other.status, 400);
    assert_eq!(code(&other), Some(&s("rest_invalid_param")));
    assert_eq!(
        other
            .body
            .get("data")
            .and_then(|d| d.get("details"))
            .and_then(|d| d.get("context"))
            .and_then(|d| d.get("code")),
        Some(&s("rest_not_in_enum"))
    );
    // `rest_not_in_enum` carries no data in the reference.
    assert_eq!(
        other
            .body
            .get("data")
            .and_then(|d| d.get("details"))
            .and_then(|d| d.get("context"))
            .and_then(|d| d.get("data")),
        Some(&Value::Null)
    );
    assert_eq!(
        other
            .body
            .get("data")
            .and_then(|d| d.get("params"))
            .and_then(|d| d.get("context")),
        Some(&s("context is not one of plugins and themes."))
    );

    let typed = setup.call(Some(1), Some(Value::Int(1)));
    assert_eq!(code(&typed), Some(&s("rest_invalid_param")));
    assert_eq!(
        typed
            .body
            .get("data")
            .and_then(|d| d.get("params"))
            .and_then(|d| d.get("context")),
        Some(&s("context is not of type string."))
    );

    // The REST server checks arguments before the permission callback: signed out, a missing context is a 400.
    assert_eq!(setup.call(None, None).status, 400);
}

#[test]
fn plugins_heading_level_1_themes_2() {
    let setup = Setup::new(true);
    setup.world.identity.grant(1, "install_plugins");
    setup.world.identity.grant(1, "install_themes");

    let plugins = setup.call(Some(1), Some(s("plugins")));
    assert_eq!(plugins.status, 200);
    assert_eq!(plugins.body.get("headingLevel"), Some(&Value::Int(1)));
    assert_eq!(plugins.body.get("needed"), Some(&Value::Bool(true)));
    assert_eq!(plugins.body.get("privateKey"), Some(&s("")));
    assert!(plugins.body.get("unavailable").is_none());

    let themes = setup.call(Some(1), Some(s("themes")));
    assert_eq!(themes.body.get("headingLevel"), Some(&Value::Int(2)));

    // The filter runs with the form's address, an empty type, no error and no context folder.
    let fired = setup.world.hooks.args_of("request_filesystem_credentials");
    assert_eq!(
        fired[0],
        vec![
            s(""),
            s(ADMIN),
            s(""),
            Value::Bool(false),
            s(""),
            Value::Null,
            Value::Bool(false),
        ]
    );
    // get_filesystem_method() is asked once per request.
    let fs = setup.fs.as_ref().unwrap();
    assert_eq!(
        fs.calls
            .borrow()
            .iter()
            .filter(|c| c.starts_with("method"))
            .count(),
        2
    );
}

#[test]
fn direct_or_a_filter_answer_decides_needed() {
    let setup = Setup::new(true);
    setup.world.identity.grant(1, "install_plugins");
    *setup.fs.as_ref().unwrap().method.borrow_mut() = FsMethod::Direct;
    let reply = setup.call(Some(1), Some(s("plugins")));
    assert_eq!(reply.body.get("needed"), Some(&Value::Bool(false)));

    let setup = Setup::new(true);
    setup.world.identity.grant(1, "install_plugins");
    setup
        .world
        .hooks
        .answers
        .borrow_mut()
        .insert("request_filesystem_credentials".into(), Value::Bool(false));
    *setup.fs.as_ref().unwrap().method.borrow_mut() = FsMethod::Direct;
    let reply = setup.call(Some(1), Some(s("plugins")));
    assert_eq!(reply.body.get("needed"), Some(&Value::Bool(true)));
}

#[test]
fn unbound_filesystem_is_unavailable_not_501() {
    let setup = Setup::new(false);
    setup.world.identity.grant(1, "update_plugins");

    let reply = setup.call(Some(1), Some(s("plugins")));
    assert_eq!(reply.status, 200);
    let body = &reply.body;
    assert_eq!(body.get("needed"), Some(&Value::Bool(true)));
    assert_eq!(body.get("types"), Some(&Value::List(Vec::new())));
    for lock in [
        "hostnameLocked",
        "usernameLocked",
        "passwordLocked",
        "connectionTypeLocked",
        "publicKeyLocked",
        "privateKeyLocked",
    ] {
        assert_eq!(body.get(lock), Some(&Value::Bool(false)), "{lock}");
    }
    assert_eq!(body.get("privateKey"), Some(&s("")));
    assert_eq!(
        body.get("unavailable"),
        Some(&Value::List(vec![s("filesystem")]))
    );
    assert_eq!(
        setup
            .world
            .hooks
            .args_of("request_filesystem_credentials")
            .len(),
        1
    );
    assert!(
        setup
            .world
            .hooks
            .args_of("fs_ftp_connection_types")
            .is_empty()
    );
}
