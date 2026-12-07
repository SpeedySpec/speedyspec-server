//! The REST upgrader skin (`WP_Admin_REST_Upgrader_Skin`) and the package error mapping (`wp_admin_package_error()`).

mod support;

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin_extensions::{
    ExtensionPorts, PackageResult, RestUpgraderSkin, Submitted, package_error,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_filesystem_contracts::{FsConstants, FsError, FsMethod, Resolved, Secret};
use speedyspec_wp_upgrader_contracts::{UpgraderError, UpgraderSkin};

use support::{FakeFilesystem, World, hook_strings, s};

const PASSWORD: &str = "hunter2-long";
const PLUGINS: &str = "/var/www/wp-content/plugins";

fn submitted(fields: &[(&str, &str)]) -> Submitted {
    let body = Value::map(fields.iter().map(|(k, v)| (*k, s(v))));
    Submitted::from_body(Some(&body))
}

fn bound(world: &World, fs: &Rc<FakeFilesystem>) -> ExtensionPorts {
    let mut ports = world.ports();
    ports.filesystem = Some(fs.clone());
    ports
}

fn skin(ports: &ExtensionPorts, fields: &[(&str, &str)]) -> RestUpgraderSkin {
    RestUpgraderSkin::new(ports, submitted(fields), "", "", false, None, 1)
}

fn upgrader_error(code: &str, message: &str, data: PhpValue) -> UpgraderError {
    UpgraderError {
        code: code.into(),
        message: message.into(),
        data,
    }
}

/// An Ajax handler's status array.
fn status() -> IndexMap<String, Value> {
    IndexMap::from([
        ("update".to_owned(), s("plugin")),
        ("slug".to_owned(), s("akismet")),
    ])
}

#[test]
fn incomplete_credentials_record_the_form_and_stop() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let skin = skin(&ports, &[("hostname", "ftp.example.org")]);

    assert!(skin.request_credentials(None, PLUGINS, false).is_none());

    let error = package_error(&skin, PackageResult::NotConnected, None, status())
        .expect("credentials are needed");
    assert_eq!(error.code, "fs_credentials_required");
    assert_eq!(
        error.message,
        "Unable to connect to the filesystem. Please confirm your credentials."
    );
    assert_eq!(error.status, Some(400));
    let Some(Value::Map(form)) = error.data.get("form") else {
        panic!("the form is in the data: {:?}", error.data);
    };
    assert_eq!(form.get("needed"), Some(&Value::Bool(true)));
    assert_eq!(form.get("hostname"), Some(&s("ftp.example.org")));
    assert_eq!(form.get("headingLevel"), Some(&Value::Int(1)));
    assert_eq!(form.get("privateKey"), Some(&s("")));
    // The handler's status array, completed (`_wp_admin_credentials_required( $form, $status )`).
    assert_eq!(error.data.get("slug"), Some(&s("akismet")));
    assert_eq!(
        error.data.get("errorCode"),
        Some(&s("fs_credentials_required"))
    );
    assert_eq!(error.data.get("errorMessage"), Some(&s(&error.message)));
    // The filter ran once, with the folder the upgrader asked about.
    let filtered = world.hooks.args_of("request_filesystem_credentials");
    assert_eq!(filtered.len(), 1);
    assert_eq!(filtered[0][4], s(PLUGINS));
}

#[test]
fn a_failed_connection_records_the_form_with_the_redacted_error() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let skin = skin(
        &ports,
        &[
            ("hostname", "ftp.example.org"),
            ("username", "me"),
            ("password", PASSWORD),
            ("private_key", "PRIVATE-KEY-BODY"),
        ],
    );

    // Complete credentials resolve (and are stored without their secrets).
    let Some(Resolved::Credentials(credentials)) = skin.request_credentials(None, PLUGINS, false)
    else {
        panic!("complete credentials resolve");
    };
    assert_eq!(credentials.password.as_str(), PASSWORD);

    // They fail to connect: the upgrader asks again with the error, and an empty context keeps the first one.
    let failed = FsError {
        code: "connect".into(),
        message: format!("Failed to log in as me with {PASSWORD} & PRIVATE-KEY-BODY"),
    };
    assert!(skin.request_credentials(Some(&failed), "", false).is_none());
    assert!(
        fs.calls
            .borrow()
            .iter()
            .filter(|call| call.starts_with("method"))
            .all(|call| call.contains(PLUGINS)),
        "{:?}",
        fs.calls.borrow()
    );

    let error = package_error(&skin, PackageResult::NotConnected, None, IndexMap::new())
        .expect("credentials are needed");
    assert_eq!(error.code, "fs_credentials_required");
    let form = error.data.get("form").expect("the form");
    let Value::Map(fields) = form else {
        panic!("a map")
    };
    let Some(Value::String(shown)) = fields.get("error") else {
        panic!("the error is shown: {fields:?}");
    };
    assert!(shown.starts_with("Failed to log in as me with"), "{shown}");
    let everything = format!("{error:?}");
    assert!(!everything.contains(PASSWORD), "{everything}");
    assert!(!everything.contains("PRIVATE-KEY-BODY"), "{everything}");
    // The filter was told the request failed.
    let filtered = world.hooks.args_of("request_filesystem_credentials");
    assert_eq!(filtered[1][3], Value::Bool(true));
}

#[test]
fn no_credentials_are_needed_for_direct() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    *fs.method.borrow_mut() = FsMethod::Direct;
    let ports = bound(&world, &fs);
    let skin = skin(&ports, &[]);
    assert!(matches!(
        skin.request_credentials(None, PLUGINS, false),
        Some(Resolved::Direct)
    ));
    assert!(package_error(&skin, PackageResult::Ok, None, status()).is_none());
}

#[test]
fn an_unbound_filesystem_stops_the_upgrade_and_answers_unavailable() {
    let world = World::new();
    let ports = world.ports();
    let skin = skin(&ports, &[]);
    assert!(skin.request_credentials(None, PLUGINS, false).is_none());
    let error = package_error(&skin, PackageResult::NotConnected, None, status())
        .expect("the area is missing");
    assert_eq!(error.code, "ss_admin_unavailable");
    assert_eq!(error.status, Some(501));
    assert_eq!(error.data.get("area"), Some(&s("filesystem")));
}

#[test]
fn the_order_of_errors_is_the_references() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let fields = [("hostname", "h"), ("username", "u"), ("password", PASSWORD)];
    let result = upgrader_error(
        "download_failed",
        &format!("Bad {PASSWORD}"),
        PhpValue::Null,
    );
    let skin_result = upgrader_error("skin_failed", "Skin said no.", PhpValue::Null);

    // 1. A recorded form wins over everything.
    let recorded = skin(&ports, &[]);
    assert!(recorded.request_credentials(None, PLUGINS, false).is_none());
    recorded.error(&upgrader_error("x", "X", PhpValue::Null));
    let error = package_error(
        &recorded,
        PackageResult::Error(&result),
        Some(&skin_result),
        status(),
    )
    .unwrap();
    assert_eq!(
        (error.code.as_str(), error.status),
        ("fs_credentials_required", Some(400))
    );

    // 2. Then the result's error, its message redacted.
    let collecting = skin(&ports, &fields);
    collecting.error(&upgrader_error("first", "First.", PhpValue::Null));
    let error = package_error(
        &collecting,
        PackageResult::Error(&result),
        Some(&skin_result),
        status(),
    )
    .unwrap();
    assert_eq!(error.code, "download_failed");
    assert_eq!(error.message, "Bad ");
    assert_eq!(error.status, Some(500));
    assert_eq!(error.data.get("errorCode"), Some(&s("download_failed")));
    assert_eq!(error.data.get("errorMessage"), Some(&s("Bad ")));
    assert_eq!(error.data.get("update"), Some(&s("plugin")));
    assert!(error.data.get("form").is_none());

    // 3. Then the skin's result.
    let error = package_error(
        &collecting,
        PackageResult::NotConnected,
        Some(&skin_result),
        status(),
    )
    .unwrap();
    assert_eq!(
        (error.code.as_str(), error.message.as_str(), error.status),
        ("skin_failed", "Skin said no.", Some(500))
    );

    // 4. Then the collected errors: the first code, one message per code joined (a string datum appended,
    //    stripped and escaped), and no `errorCode`.
    collecting.error(&upgrader_error(
        "second",
        "Second.",
        PhpValue::Str(b"<b>more</b> & less".to_vec()),
    ));
    collecting.error(&upgrader_error("first", "First again.", PhpValue::Null));
    let error = package_error(&collecting, PackageResult::NotConnected, None, status()).unwrap();
    assert_eq!(error.code, "first");
    assert_eq!(error.message, "First., Second. more &amp; less");
    assert_eq!(error.status, Some(500));
    assert_eq!(error.data.get("errorMessage"), Some(&s(&error.message)));
    assert!(error.data.get("errorCode").is_none());

    // 5. Then no filesystem: the fallback message.
    let quiet = skin(&ports, &fields);
    let error = package_error(&quiet, PackageResult::NotConnected, None, status()).unwrap();
    assert_eq!(error.code, "unable_to_connect_to_filesystem");
    assert_eq!(
        error.message,
        "Unable to connect to the filesystem. Please confirm your credentials."
    );
    assert_eq!(error.status, Some(500));
    assert_eq!(
        error.data.get("errorCode"),
        Some(&s("unable_to_connect_to_filesystem"))
    );

    // 6. Otherwise nothing failed.
    assert!(package_error(&quiet, PackageResult::Ok, None, status()).is_none());
}

#[test]
fn not_connected_passes_the_filesystem_error_escaped_and_redacted() {
    let world = World::new();
    // A filter answers credentials even though the connection failed: no form is recorded.
    world.hooks.answers.borrow_mut().insert(
        "request_filesystem_credentials".into(),
        Value::map([("hostname", s("h")), ("password", s(PASSWORD))]),
    );
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let skin = skin(&ports, &[("password", PASSWORD)]);
    let failed = FsError {
        code: "connect".into(),
        message: format!("Could not <log in> with {PASSWORD}"),
    };
    assert!(
        skin.request_credentials(Some(&failed), PLUGINS, false)
            .is_some()
    );
    let error = package_error(&skin, PackageResult::NotConnected, None, status()).unwrap();
    assert_eq!(error.code, "unable_to_connect_to_filesystem");
    assert_eq!(error.message, "Could not &lt;log in&gt; with ");
    assert!(!format!("{error:?}").contains(PASSWORD));
}

#[test]
fn feedback_is_redacted() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    *fs.constants.borrow_mut() = FsConstants {
        ftp_pass: Some(Secret::new("constant-pass-9".into())),
        ..FsConstants::default()
    };
    let ports = bound(&world, &fs);
    let skin = skin(
        &ports,
        &[("password", PASSWORD), ("private_key", "KEYKEYKEYKEY")],
    );

    skin.feedback(&format!("Connecting with {PASSWORD}…"));
    skin.feedback("  ");
    skin.feedback("  Unpacking the package…  ");
    skin.feedback("Key KEYKEYKEYKEY and constant constant-pass-9.");
    skin.error(&upgrader_error(
        "fs_error",
        &format!("Login {PASSWORD} refused"),
        PhpValue::Str(format!("as {PASSWORD}").into_bytes()),
    ));

    let messages = skin.messages();
    assert_eq!(
        messages,
        vec![
            "Connecting with …".to_owned(),
            "Unpacking the package…".to_owned(),
            "Key  and constant .".to_owned(),
            // The error's line too, as `WP_Upgrader_Skin::error()` feeds it back.
            "Login  refused as".to_owned(),
        ]
    );
    let error = package_error(&skin, PackageResult::NotConnected, None, status()).unwrap();
    assert_eq!(error.message, "Login  refused as");
    assert!(!format!("{error:?}").contains(PASSWORD));
}

#[test]
fn errors_are_fed_back_as_messages() {
    let world = World::new();
    let ports = world.ports();
    let skin = skin(&ports, &[("password", PASSWORD)]);

    skin.feedback("Installing the plugin…");
    skin.error(&upgrader_error(
        "folder_exists",
        "Destination folder already exists.",
        PhpValue::Null,
    ));
    // A string datum: stripped of tags, escaped, redacted, after a space.
    skin.error(&upgrader_error(
        "copy_failed",
        "Could not copy file.",
        PhpValue::Str(format!("<code>/tmp/x & {PASSWORD}/y</code>").into_bytes()),
    ));
    // A datum PHP finds empty (`"0"`) or that is not a string adds nothing.
    skin.error(&upgrader_error(
        "zero",
        "Zero.",
        PhpValue::Str(b"0".to_vec()),
    ));
    skin.error(&upgrader_error("number", "Number.", PhpValue::Int(3)));

    assert_eq!(
        skin.messages(),
        vec![
            "Installing the plugin…".to_owned(),
            "Destination folder already exists.".to_owned(),
            "Could not copy file. /tmp/x &amp; /y".to_owned(),
            "Zero.".to_owned(),
            "Number.".to_owned(),
        ]
    );
    // The errors are still collected for package_error.
    let error = package_error(&skin, PackageResult::NotConnected, None, status()).unwrap();
    assert_eq!(error.code, "folder_exists");
    assert!(!format!("{error:?}").contains(PASSWORD));
}

#[test]
fn a_short_password_goes_only_as_a_whole_token() {
    let world = World::new();
    let ports = world.ports();
    let skin = skin(&ports, &[("password", "abc")]);
    skin.feedback("abc abcd xabc (abc)");
    assert_eq!(skin.messages(), vec![" abcd xabc ()".to_owned()]);
}

#[test]
fn hide_process_failed_only_for_a_fresh_upload() {
    let world = World::new();
    let ports = world.ports();
    let folder_exists = upgrader_error(
        "folder_exists",
        "Destination folder already exists.",
        PhpValue::Null,
    );
    let other = upgrader_error("incompatible_archive", "No.", PhpValue::Null);

    let upload = RestUpgraderSkin::new(&ports, Submitted::default(), "", "", true, None, 1);
    assert!(upload.hide_process_failed(&folder_exists));
    assert!(!upload.hide_process_failed(&other));

    let overwrite = RestUpgraderSkin::new(
        &ports,
        Submitted::default(),
        "",
        "update-plugin",
        true,
        None,
        1,
    );
    assert!(!overwrite.hide_process_failed(&folder_exists));
    assert_eq!(overwrite.overwrite(), "update-plugin");

    let directory = RestUpgraderSkin::new(&ports, Submitted::default(), "", "", false, None, 1);
    assert!(!directory.hide_process_failed(&folder_exists));
}

#[test]
fn the_api_is_the_skins() {
    let world = World::new();
    let ports = world.ports();
    let api = PhpValue::Object {
        class: "stdClass".into(),
        properties: Vec::new(),
    };
    let skin = RestUpgraderSkin::new(
        &ports,
        Submitted::default(),
        "",
        "",
        false,
        Some(api.clone()),
        2,
    );
    assert_eq!(skin.api(), Some(&api));
    assert!(
        RestUpgraderSkin::new(&ports, Submitted::default(), "", "", false, None, 2)
            .api()
            .is_none()
    );
}

#[test]
fn the_stored_option_never_keeps_the_password() {
    let world = World::new();
    world.options.values.borrow_mut().insert(
        "ftp_credentials".into(),
        hook_strings(&[("hostname", "h"), ("username", "u")]),
    );
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let skin = skin(&ports, &[("password", PASSWORD)]);
    assert!(skin.request_credentials(None, PLUGINS, false).is_some());
    let updates = world.options.updates.borrow();
    assert_eq!(updates.len(), 1);
    assert!(!format!("{:?}", updates[0].1).contains(PASSWORD));
}

/// A result's `Debug` names the error's code only: its message (which may quote a secret or a path) is never printed.
#[test]
fn package_result_debug_prints_codes_only() {
    let error = UpgraderError {
        code: "download_failed".into(),
        message: format!("Could not log in with {PASSWORD}"),
        data: PhpValue::Null,
    };
    let printed = format!("{:?}", PackageResult::Error(&error));
    assert_eq!(printed, r#"Error("download_failed")"#);
    assert!(!printed.contains(PASSWORD));
    assert_eq!(format!("{:?}", PackageResult::NotConnected), "NotConnected");
    assert_eq!(format!("{:?}", PackageResult::Ok), "Ok");
}
