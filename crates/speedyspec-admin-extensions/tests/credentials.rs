//! Filesystem credentials: resolution (`wp_admin_filesystem_credentials()`), the form
//! (`_wp_admin_filesystem_credentials_form_data()`), `fs_credentials_required` and redaction.

mod support;

use std::rc::Rc;

use speedyspec_admin_extensions::{
    Answer, CREDENTIAL_FIELDS, FormError, Submitted, credentials_required, form, redact, resolve,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_filesystem_contracts::{
    ConnectionType, FsConstants, FsContext, FsCredentials, FsMethod, Resolved, Secret, Transports,
};
use speedyspec_wp_hooks_contracts::HookValue;

use support::{FakeFilesystem, World, hook_strings, s};

const FORM_POST: &str = "https://site.test/wp-admin/";

fn submitted(fields: &[(&str, &str)]) -> Submitted {
    let body = Value::map(fields.iter().map(|(k, v)| (*k, s(v))));
    Submitted::from_body(Some(&body))
}

fn bound(world: &World, fs: &Rc<FakeFilesystem>) -> speedyspec_admin_extensions::ExtensionPorts {
    let mut ports = world.ports();
    ports.filesystem = Some(fs.clone());
    ports
}

fn here() -> FsContext {
    FsContext::Path(String::new())
}

#[test]
fn the_fields_are_the_references() {
    assert_eq!(
        CREDENTIAL_FIELDS,
        [
            "hostname",
            "username",
            "password",
            "public_key",
            "private_key",
            "connection_type"
        ]
    );
}

#[test]
fn submitted_keeps_strings_of_the_fields_only() {
    let body = Value::map([
        ("hostname", s("h")),
        ("username", Value::Int(3)),
        ("password", s("pw-secret-long")),
        ("other", s("x")),
    ]);
    let submitted = Submitted::from_body(Some(&body));
    assert_eq!(submitted.get("hostname"), Some("h"));
    assert_eq!(submitted.get("username"), None);
    assert_eq!(submitted.get("other"), None);
    assert_eq!(submitted.get("password"), Some("pw-secret-long"));
    // Never printed.
    assert!(!format!("{submitted:?}").contains("pw-secret-long"));
    assert!(Submitted::from_body(None).get("hostname").is_none());
    assert!(
        Submitted::from_body(Some(&s("x")))
            .get("hostname")
            .is_none()
    );
}

#[test]
fn the_filter_answer_wins() {
    let world = World::new();
    world
        .hooks
        .answers
        .borrow_mut()
        .insert("request_filesystem_credentials".into(), Value::Bool(true));
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);

    let answer = resolve(&ports, &submitted(&[]), FORM_POST, None, &here(), false).unwrap();

    assert!(matches!(answer, Answer::Resolved(Resolved::Direct)));
    assert!(fs.calls.borrow().is_empty(), "{:?}", fs.calls.borrow());
    assert_eq!(
        world.hooks.args_of("request_filesystem_credentials"),
        vec![vec![
            s(""),
            s(FORM_POST),
            s(""),
            Value::Bool(false),
            s(""),
            Value::Null,
            Value::Bool(false),
        ]]
    );
}

#[test]
fn the_filter_answering_false_is_incomplete() {
    let world = World::new();
    world
        .hooks
        .answers
        .borrow_mut()
        .insert("request_filesystem_credentials".into(), Value::Bool(false));
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);

    let answer = resolve(&ports, &submitted(&[]), FORM_POST, None, &here(), false).unwrap();
    assert!(matches!(answer, Answer::Incomplete(_)));
    assert!(world.options.updates.borrow().is_empty());
}

#[test]
fn the_filter_answering_credentials_resolves_them() {
    let world = World::new();
    world.hooks.answers.borrow_mut().insert(
        "request_filesystem_credentials".into(),
        Value::map([
            ("hostname", s("f.example")),
            ("port", s("2222")),
            ("username", s("fu")),
            ("password", s("fp-secret")),
            ("connection_type", s("ssh")),
        ]),
    );
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);

    let Answer::Resolved(Resolved::Credentials(c)) =
        resolve(&ports, &submitted(&[]), FORM_POST, None, &here(), false).unwrap()
    else {
        panic!("credentials");
    };
    assert_eq!(c.hostname, "f.example");
    assert_eq!(c.port, Some(2222));
    assert_eq!(c.username, "fu");
    assert_eq!(c.password.as_str(), "fp-secret");
    assert_eq!(c.connection_type, ConnectionType::Ssh);
    assert!(fs.calls.borrow().is_empty());
}

#[test]
fn direct_method_needs_nothing() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    *fs.method.borrow_mut() = FsMethod::Direct;
    let ports = bound(&world, &fs);

    let answer = resolve(
        &ports,
        &submitted(&[("hostname", "h"), ("username", "u"), ("password", "p")]),
        FORM_POST,
        None,
        &here(),
        true,
    )
    .unwrap();

    assert!(matches!(answer, Answer::Resolved(Resolved::Direct)));
    assert!(world.options.updates.borrow().is_empty());
    assert_eq!(
        *fs.calls.borrow(),
        vec![r#"method Path("") true"#.to_owned()]
    );
}

#[test]
fn an_unbound_filesystem_is_unavailable_after_the_filter() {
    let world = World::new();
    let ports = world.ports();
    let error =
        resolve(&ports, &submitted(&[]), FORM_POST, None, &here(), false).expect_err("unavailable");
    assert_eq!(
        error,
        speedyspec_admin_contracts::AdminError::Unavailable {
            area: "filesystem".into()
        }
    );
    assert_eq!(
        world.hooks.args_of("request_filesystem_credentials").len(),
        1
    );
}

#[test]
fn constants_beat_submitted_beat_stored() {
    let world = World::new();
    world.options.values.borrow_mut().insert(
        "ftp_credentials".into(),
        hook_strings(&[("hostname", "old"), ("username", "u0")]),
    );
    let fs = Rc::new(FakeFilesystem::default());
    fs.constants.borrow_mut().ftp_user = Some("u2".into());
    let ports = bound(&world, &fs);

    let answer = resolve(
        &ports,
        &submitted(&[
            ("hostname", "ftp://h.example:2121"),
            ("username", "u1"),
            ("password", "p1-long-secret"),
        ]),
        FORM_POST,
        None,
        &here(),
        false,
    )
    .unwrap();

    let Answer::Resolved(Resolved::Credentials(c)) = answer else {
        panic!("resolved credentials");
    };
    assert_eq!(c.hostname, "h.example");
    assert_eq!(c.port, Some(2121));
    assert_eq!(c.username, "u2");
    assert_eq!(c.password.as_str(), "p1-long-secret");
    assert_eq!(c.connection_type, ConnectionType::Ftp);
    assert!(!format!("{c:?}").contains("p1-long-secret"));

    assert_eq!(
        *world.options.updates.borrow(),
        vec![(
            "ftp_credentials".to_owned(),
            hook_strings(&[
                ("hostname", "h.example:2121"),
                ("username", "u2"),
                ("connection_type", "ftp"),
            ]),
            HookValue::Bool(false),
        )]
    );
}

#[test]
fn stored_values_fill_what_is_not_submitted() {
    let world = World::new();
    world.options.values.borrow_mut().insert(
        "ftp_credentials".into(),
        hook_strings(&[
            ("hostname", "stored.example:21"),
            ("username", "su"),
            ("connection_type", "ftps"),
        ]),
    );
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);

    // "0" is empty(): no password, so incomplete.
    let zero = resolve(
        &ports,
        &submitted(&[("password", "0"), ("username", "")]),
        FORM_POST,
        None,
        &here(),
        false,
    )
    .unwrap();
    assert!(matches!(zero, Answer::Incomplete(_)));

    let Answer::Resolved(Resolved::Credentials(c)) = resolve(
        &ports,
        &submitted(&[("password", "pw")]),
        FORM_POST,
        None,
        &here(),
        false,
    )
    .unwrap() else {
        panic!("the stored values complete the credentials");
    };
    assert_eq!(c.hostname, "stored.example");
    assert_eq!(c.port, Some(21));
    assert_eq!(c.username, "su");
    assert_eq!(c.connection_type, ConnectionType::Ftps);
}

#[test]
fn an_error_never_resolves() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let error = speedyspec_wp_filesystem_contracts::FsError {
        code: "connect".into(),
        message: "no".into(),
    };
    let answer = resolve(
        &ports,
        &submitted(&[("hostname", "h"), ("username", "u"), ("password", "p")]),
        FORM_POST,
        Some(&error),
        &here(),
        false,
    )
    .unwrap();
    assert!(matches!(answer, Answer::Incomplete(_)));
    assert!(world.options.updates.borrow().is_empty());
    // A WP_Error reaches the filter as a truthy `true`.
    assert_eq!(
        world.hooks.args_of("request_filesystem_credentials")[0][3],
        Value::Bool(true)
    );
}

#[test]
fn ssh_needs_both_keys() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    fs.constants.borrow_mut().fs_method = Some("ssh2".into());
    *fs.method.borrow_mut() = FsMethod::Ssh2;
    let ports = bound(&world, &fs);

    let one_key = resolve(
        &ports,
        &submitted(&[
            ("hostname", "h"),
            ("username", "u"),
            ("public_key", "/keys/id.pub"),
        ]),
        FORM_POST,
        None,
        &here(),
        false,
    )
    .unwrap();
    let Answer::Incomplete(c) = one_key else {
        panic!("incomplete with one key");
    };
    assert_eq!(c.connection_type, ConnectionType::Ssh);

    let both = resolve(
        &ports,
        &submitted(&[
            ("hostname", "h"),
            ("username", "u"),
            ("public_key", "/keys/id.pub"),
            ("private_key", "/keys/id"),
        ]),
        FORM_POST,
        None,
        &here(),
        false,
    )
    .unwrap();
    let Answer::Resolved(Resolved::Credentials(c)) = both else {
        panic!("resolved with both keys");
    };
    assert_eq!(c.connection_type, ConnectionType::Ssh);
    assert_eq!(c.private_key.as_str(), "/keys/id");
    // The keys are never stored.
    assert_eq!(
        world.options.updates.borrow().last().map(|u| u.1.clone()),
        Some(hook_strings(&[
            ("hostname", "h"),
            ("username", "u"),
            ("connection_type", "ssh"),
        ]))
    );
}

#[test]
fn redacts_long_secrets_anywhere_and_short_ones_as_tokens() {
    let world = World::new();
    let h = world.helpers.as_ref();
    let none = FsConstants::default();
    assert_eq!(
        redact(
            h,
            "login hunter2-long failed",
            &submitted(&[("password", "hunter2-long")]),
            &none
        ),
        "login  failed"
    );
    assert_eq!(
        redact(
            h,
            "xhunter2-longx",
            &submitted(&[("password", "hunter2-long")]),
            &none
        ),
        "xx"
    );
    assert_eq!(
        redact(h, "abcdef abc.", &submitted(&[("password", "abc")]), &none),
        "abcdef ."
    );
    // A short secret that starts and ends with punctuation goes wherever it is.
    assert_eq!(
        redact(h, "x#!#y", &submitted(&[("password", "#!#")]), &none),
        "xy"
    );
    // The esc_html()'d form goes too.
    assert_eq!(
        redact(
            h,
            "bad p&lt;ss&amp;word&quot; here; raw p<ss&word\" too",
            &submitted(&[("password", "p<ss&word\"")]),
            &none
        ),
        "bad  here; raw  too"
    );
    // The keys and the FTP_* secrets, which win over what was submitted.
    let constants = FsConstants {
        ftp_pass: Some(Secret::new("const-pass-long".into())),
        ftp_prikey: Some(Secret::new("PRIVKEYDATA".into())),
        ..FsConstants::default()
    };
    assert_eq!(
        redact(
            h,
            "a const-pass-long b PRIVKEYDATA c pub-key-text",
            &submitted(&[("public_key", "pub-key-text")]),
            &constants
        ),
        "a  b  c "
    );
    // Nothing to redact: unchanged.
    assert_eq!(redact(h, "plain", &submitted(&[]), &none), "plain");
}

#[test]
fn an_unknown_reference_in_a_secret_is_redacted_as_esc_html_escapes_it() {
    let world = World::new();
    let h = world.helpers.as_ref();
    // wp_kses_normalize_entities() makes `&foo;` (no such entity) `&amp;foo;`.
    let none = FsConstants::default();
    assert_eq!(
        redact(
            h,
            "Could not log in: pw&amp;foo;secret was refused",
            &submitted(&[("password", "pw&foo;secret")]),
            &none
        ),
        "Could not log in:  was refused"
    );
    // Short: as a whole token only, where it starts or ends with a word character.
    assert_eq!(
        redact(
            h,
            "bad a&amp;b. x a&amp;bc",
            &submitted(&[("password", "a&b")]),
            &none
        ),
        "bad . x a&amp;bc"
    );
}

#[test]
fn a_numeric_reference_in_a_secret_is_redacted_as_esc_html_escapes_it() {
    let world = World::new();
    let h = world.helpers.as_ref();
    // wp_kses_normalize_entities() pads a decimal reference to three digits: `&#38;` is `&#038;`.
    let none = FsConstants::default();
    assert_eq!(
        redact(
            h,
            "denied for pass&#038;word-long, and pass&#38;word-long",
            &submitted(&[("password", "pass&#38;word-long")]),
            &none
        ),
        "denied for , and "
    );
}

#[test]
fn form_types_follow_transports_and_the_filter() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    *fs.transports.borrow_mut() = Transports {
        ftp_ext: true,
        sockets: false,
        ssh2: true,
    };
    let ports = bound(&world, &fs);
    let credentials = FsCredentials {
        hostname: "h.example".into(),
        port: Some(2121),
        username: "u".into(),
        password: Secret::new("pw".into()),
        public_key: Secret::new("/keys/id.pub".into()),
        private_key: Secret::new("/keys/id".into()),
        connection_type: ConnectionType::Ftps,
    };

    let form = form(
        &ports,
        &credentials,
        &FsMethod::FtpExt,
        FormError::None,
        &here(),
        2,
    )
    .unwrap();
    let value = form.to_value();

    assert_eq!(
        value.get("types"),
        Some(&Value::List(vec![
            Value::map([("value", s("ftp")), ("label", s("FTP"))]),
            Value::map([("value", s("ftps")), ("label", s("FTPS (SSL)"))]),
            Value::map([("value", s("ssh")), ("label", s("SSH2"))]),
        ]))
    );
    let Some(Value::String(description)) = value.get("description") else {
        panic!("a description");
    };
    assert!(description.ends_with(
        "Please enter your FTP or SSH credentials to proceed. If you do not remember your credentials, you should contact your web host."
    ));
    assert_eq!(
        value.get("labels"),
        Some(&Value::map([
            ("username", s("FTP/SSH Username")),
            ("password", s("FTP/SSH Password")),
        ]))
    );
    assert_eq!(value.get("privateKey"), Some(&s("")));
    assert_eq!(value.get("publicKey"), Some(&s("/keys/id.pub")));
    assert_eq!(value.get("hostname"), Some(&s("h.example:2121")));
    assert_eq!(value.get("connectionType"), Some(&s("ftps")));
    assert_eq!(value.get("headingLevel"), Some(&Value::Int(2)));
    assert_eq!(value.get("heading"), Some(&s("Connection Information")));
    assert_eq!(value.get("error"), Some(&Value::Null));
    assert_eq!(value.get("needed"), Some(&Value::Bool(false)));
    assert_eq!(value.get("passwordLocked"), Some(&Value::Bool(false)));

    let fired = world.hooks.args_of("fs_ftp_connection_types");
    assert_eq!(fired.len(), 1);
    let args = &fired[0];
    assert_eq!(args.len(), 5);
    assert_eq!(
        args[0],
        Value::map([
            ("ftp", s("FTP")),
            ("ftps", s("FTPS (SSL)")),
            ("ssh", s("SSH2"))
        ])
    );
    assert_eq!(args[1].get("hostname"), Some(&s("h.example")));
    assert_eq!(args[1].get("port"), Some(&s("2121")));
    assert_eq!(args[1].get("connection_type"), Some(&s("ftps")));
    assert_eq!(args[2], s("ftpext"));
    assert_eq!(args[3], Value::Bool(false));
    assert_eq!(args[4], s(""));
}

#[test]
fn form_texts_without_ssh_and_with_an_error() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    *fs.transports.borrow_mut() = Transports {
        ftp_ext: false,
        sockets: true,
        ssh2: false,
    };
    fs.constants.borrow_mut().ftp_pass = Some(Secret::new("x".into()));
    fs.constants.borrow_mut().ftp_ssl = true;
    let ports = bound(&world, &fs);
    let credentials = FsCredentials {
        hostname: String::new(),
        port: None,
        username: String::new(),
        password: Secret::new(String::new()),
        public_key: Secret::new(String::new()),
        private_key: Secret::new(String::new()),
        connection_type: ConnectionType::Ftp,
    };

    let value = form(
        &ports,
        &credentials,
        &FsMethod::FtpSockets,
        FormError::Generic,
        &here(),
        1,
    )
    .unwrap()
    .to_value();
    assert_eq!(
        value.get("types"),
        Some(&Value::List(vec![Value::map([
            ("value", s("ftp")),
            ("label", s("FTP"))
        ])]))
    );
    assert_eq!(
        value.get("description"),
        Some(&s(
            "To perform the requested action, WordPress needs to access your web server. Please enter your FTP credentials to proceed. If you do not remember your credentials, you should contact your web host."
        ))
    );
    assert_eq!(
        value.get("error"),
        Some(&s(
            "<strong>Error:</strong> Could not connect to the server. Please verify the settings are correct."
        ))
    );
    assert_eq!(value.get("needed"), Some(&Value::Bool(true)));
    assert_eq!(value.get("passwordLocked"), Some(&Value::Bool(true)));
    assert_eq!(value.get("connectionTypeLocked"), Some(&Value::Bool(true)));

    let fs_error = speedyspec_wp_filesystem_contracts::FsError {
        code: "fs_error".into(),
        message: "Bad <host>".into(),
    };
    let value = form(
        &ports,
        &credentials,
        &FsMethod::FtpSockets,
        FormError::Fs(fs_error),
        &here(),
        1,
    )
    .unwrap()
    .to_value();
    assert_eq!(value.get("error"), Some(&s("Bad &lt;host&gt;")));
}

#[test]
fn credentials_required_carries_the_form() {
    let world = World::new();
    let fs = Rc::new(FakeFilesystem::default());
    let ports = bound(&world, &fs);
    let credentials = FsCredentials {
        hostname: "h".into(),
        port: None,
        username: "u".into(),
        password: Secret::new("secret-password".into()),
        public_key: Secret::new(String::new()),
        private_key: Secret::new("secret-private".into()),
        connection_type: ConnectionType::Ftp,
    };
    let form = form(
        &ports,
        &credentials,
        &FsMethod::FtpExt,
        FormError::None,
        &here(),
        1,
    )
    .unwrap();
    let reply = credentials_required(&ports, form).into_reply();
    assert_eq!(reply.status, 400);
    assert_eq!(reply.body.get("code"), Some(&s("fs_credentials_required")));
    assert_eq!(
        reply.body.get("message"),
        Some(&s(
            "Unable to connect to the filesystem. Please confirm your credentials."
        ))
    );
    let data = reply.body.get("data").expect("data");
    assert_eq!(data.get("status"), Some(&Value::Int(400)));
    assert_eq!(
        data.get("form").and_then(|f| f.get("hostname")),
        Some(&s("h"))
    );
    let printed = format!("{:?}", reply.body);
    assert!(!printed.contains("secret-password"));
    assert!(!printed.contains("secret-private"));
}
