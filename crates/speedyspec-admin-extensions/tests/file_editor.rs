//! `POST file-editor/save` and `POST file-editor/warning`: the Theme and Plugin File Editors' Update File and their
//! warning's "I understand". A path that leaves its theme or plugin is refused before the editor is asked.

mod support;

use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{AdminCall, AdminReply, RouteHandler, RouteName, RouteRegistry};
use speedyspec_admin_extensions::{
    ExtensionPortsFactory, FILE_EDITOR_SAVE, FILE_EDITOR_WARNING, extensions_registrar,
};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_filesystem_contracts::{EditError, EditTarget};

use support::{FakeFileEditor, FakePlugins, FakeThemes, World, php_array, php_str, s};

const THEME: &str = "twentytwenty";
const PLUGIN: &str = "akismet/akismet.php";
const ADMIN: u64 = 1;
const NOBODY: u64 = 2;

struct Setup {
    world: Rc<World>,
    themes: Option<Rc<FakeThemes>>,
    plugins: Option<Rc<FakePlugins>>,
    editor: Option<Rc<FakeFileEditor>>,
}

impl Setup {
    /// An administrator (user 1) who may edit themes and plugins, user 2 who may not; `twentytwenty` active with
    /// `style.css` and `functions.php`, `akismet` and `hello` installed; `themes`, `plugins` and `file-editor` bound.
    fn new() -> Setup {
        let world = World::new();
        world.identity.grant(ADMIN, "edit_themes");
        world.identity.grant(ADMIN, "edit_plugins");
        let themes = FakeThemes::default();
        themes.install(THEME, "Twenty Twenty", false);
        *themes.active.borrow_mut() = THEME.into();
        themes.editable.borrow_mut().insert(
            THEME.into(),
            vec!["style.css".into(), "functions.php".into()],
        );
        let plugins = FakePlugins::default();
        plugins.install(PLUGIN, "Akismet");
        plugins.install("hello.php", "Hello Dolly");
        plugins.files_of.borrow_mut().insert(
            PLUGIN.into(),
            vec![
                PLUGIN.into(),
                "akismet/readme.txt".into(),
                "akismet/data.exe".into(),
            ],
        );
        *plugins.extensions.borrow_mut() = vec!["php".into(), "txt".into()];
        for file in [
            PLUGIN,
            "akismet/readme.txt",
            "akismet/data.exe",
            "hello.php",
        ] {
            world.helpers.plugin_files.borrow_mut().push(file.into());
        }
        Setup {
            world: Rc::new(world),
            themes: Some(Rc::new(themes)),
            plugins: Some(Rc::new(plugins)),
            editor: Some(Rc::new(FakeFileEditor::default())),
        }
    }

    fn themes(&self) -> &FakeThemes {
        self.themes.as_deref().expect("themes bound")
    }

    fn plugins(&self) -> &FakePlugins {
        self.plugins.as_deref().expect("plugins bound")
    }

    fn editor(&self) -> &FakeFileEditor {
        self.editor.as_deref().expect("file-editor bound")
    }

    fn factory(&self) -> ExtensionPortsFactory {
        let world = self.world.clone();
        let (themes, plugins, editor) = (
            self.themes.clone(),
            self.plugins.clone(),
            self.editor.clone(),
        );
        Rc::new(move || {
            let mut ports = world.ports();
            ports.themes = themes.clone().map(|t| t as _);
            ports.plugins = plugins.clone().map(|p| p as _);
            ports.file_editor = editor.clone().map(|e| e as _);
            ports
        })
    }

    /// `POST {route}` with `body`, as `user`, through the plain route the registrar registers.
    fn call(&self, route: &str, user: Option<u64>, body: Value) -> AdminReply {
        let routes = MemoryRouteRegistry::new();
        extensions_registrar(self.factory())(&MemoryPageRegistry::new(), &routes);
        let registered = routes
            .routes()
            .into_iter()
            .find(|r| r.name.as_str() == route)
            .expect("the route is registered");
        assert_eq!(registered.methods, vec![RestMethod::Post]);
        assert!(registered.hooks.is_empty(), "a plain route fires no hook");
        let RouteHandler::Plain(handler) = registered.handler else {
            panic!("a plain route");
        };
        let call = AdminCall {
            route: RouteName::new(route).unwrap(),
            method: RestMethod::Post,
            path_params: BTreeMap::new(),
            query: BTreeMap::new(),
            body,
            user,
            headers: BTreeMap::new(),
            raw_body: Vec::new(),
        };
        handler.handle(&call).expect("an answer")
    }

    fn save(&self, user: Option<u64>, body: Value) -> AdminReply {
        self.call(FILE_EDITOR_SAVE, user, body)
    }

    fn warning(&self, user: Option<u64>, pointer: &str) -> AdminReply {
        self.call(
            FILE_EDITOR_WARNING,
            user,
            Value::map([("pointer", s(pointer))]),
        )
    }

    /// Nothing reached the editor, and no loopback cookie was minted.
    fn assert_untouched(&self) {
        if let Some(editor) = &self.editor {
            assert!(editor.edits.borrow().is_empty(), "the editor was asked");
        }
        assert_eq!(self.world.loopback.minted.get(), 0, "a cookie was minted");
    }
}

/// A save of `file` of `kind` (`theme` or `plugin`) whose owner is `owner`.
fn save_body(kind: &str, owner: &str, file: &str) -> Value {
    Value::map([
        ("kind", s(kind)),
        (kind, s(owner)),
        ("file", s(file)),
        ("newcontent", s("<?php\n// edited\n")),
        ("nonce", s("abc123")),
    ])
}

fn code(reply: &AdminReply) -> &str {
    match reply.body.get("code") {
        Some(Value::String(code)) => code,
        other => panic!("no code: {other:?} in {:?}", reply.body),
    }
}

fn message(reply: &AdminReply) -> &str {
    match reply.body.get("message") {
        Some(Value::String(message)) => message,
        other => panic!("no message: {other:?}"),
    }
}

fn data(reply: &AdminReply) -> &Value {
    reply.body.get("data").expect("data")
}

fn notice(reply: &AdminReply) -> (Value, Value) {
    let notice = data(reply).get("notice").expect("a notice");
    (
        notice.get("markup").cloned().expect("markup"),
        notice.get("message").cloned().expect("message"),
    )
}

fn refused(reply: &AdminReply, status: u16, want: &str, text: &str) {
    assert_eq!(reply.status, status, "{:?}", reply.body);
    assert_eq!(code(reply), want);
    assert_eq!(message(reply), text);
}

const CANNOT_EDIT: &str = "Sorry, that file cannot be edited.";
const NO_THEME: &str = "The requested theme does not exist.";

#[test]
fn edit_needs_the_kind_capability_403_unauthorized() {
    let setup = Setup::new();
    setup.world.identity.grant(NOBODY, "edit_plugins");
    refused(
        &setup.save(Some(NOBODY), save_body("theme", THEME, "style.css")),
        403,
        "unauthorized",
        "Sorry, you are not allowed to edit templates for this site.",
    );
    let only_themes = Setup::new();
    only_themes.world.identity.grant(NOBODY, "edit_themes");
    refused(
        &only_themes.save(Some(NOBODY), save_body("plugin", PLUGIN, PLUGIN)),
        403,
        "unauthorized",
        "Sorry, you are not allowed to edit plugins for this site.",
    );
    refused(
        &setup.save(None, save_body("theme", THEME, "style.css")),
        401,
        "rest_not_logged_in",
        "You are not currently logged in.",
    );
    // The arguments are checked first, as the REST server does.
    let missing = setup.save(Some(NOBODY), Value::map([("kind", s("theme"))]));
    assert_eq!(code(&missing), "rest_missing_callback_param");
    let wrong = setup.save(Some(ADMIN), save_body("widget", THEME, "style.css"));
    assert_eq!(code(&wrong), "rest_invalid_param");
    // `rest_not_in_enum` carries no data in the reference.
    let kind = data(&wrong).get("details").and_then(|d| d.get("kind"));
    assert_eq!(
        kind.and_then(|d| d.get("code")),
        Some(&s("rest_not_in_enum"))
    );
    assert_eq!(kind.and_then(|d| d.get("data")), Some(&Value::Null));
    assert!(setup.themes().calls.borrow().is_empty());
    setup.assert_untouched();
    only_themes.assert_untouched();
}

/// A theme's name and file that leave their folder are refused before the `themes` area: with nothing bound, the
/// answer is the path error, not 501 `themes`.
#[test]
fn theme_path_errors_come_before_the_themes_area() {
    let mut setup = Setup::new();
    (setup.themes, setup.plugins, setup.editor) = (None, None, None);
    refused(
        &setup.save(Some(ADMIN), save_body("theme", THEME, "../wp-config.php")),
        403,
        "disallowed_theme_file",
        CANNOT_EDIT,
    );
    refused(
        &setup.save(Some(ADMIN), save_body("theme", "../other", "style.css")),
        404,
        "non_existent_theme",
        NO_THEME,
    );
    // A file that stays in its folder needs the theme: the area is asked for.
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "style.css"));
    assert_eq!(reply.status, 501, "{reply:?}");
    assert_eq!(code(&reply), "ss_admin_unavailable");
}

#[test]
fn dot_dot_file_is_403_before_the_port() {
    let setup = Setup::new();
    refused(
        &setup.save(Some(ADMIN), save_body("theme", THEME, "../wp-config.php")),
        403,
        "disallowed_theme_file",
        CANNOT_EDIT,
    );
    assert!(
        setup.themes().calls.borrow().is_empty(),
        "the theme file is refused before the theme is read"
    );
    for file in [
        "../wp-config.php",
        "../../wp-config.php",
        "akismet/../../x.php",
    ] {
        refused(
            &setup.save(Some(ADMIN), save_body("plugin", PLUGIN, file)),
            403,
            "bad_plugin_file_path",
            CANNOT_EDIT,
        );
    }
    // Without a plugin the file is taken as the plugin: still refused.
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", "", "../wp-config.php")),
        403,
        "bad_plugin_file_path",
        CANNOT_EDIT,
    );
    setup.assert_untouched();
}

#[test]
fn theme_with_slash_is_404() {
    let setup = Setup::new();
    refused(
        &setup.save(
            Some(ADMIN),
            save_body("theme", "twentytwenty/../x", "style.css"),
        ),
        404,
        "non_existent_theme",
        NO_THEME,
    );
    assert!(setup.themes().calls.borrow().is_empty());
    // A theme that is not installed.
    refused(
        &setup.save(Some(ADMIN), save_body("theme", "acme/child", "style.css")),
        404,
        "non_existent_theme",
        NO_THEME,
    );
    // A file that is not one of the theme's editable files.
    refused(
        &setup.save(Some(ADMIN), save_body("theme", THEME, "secret.json")),
        403,
        "disallowed_theme_file",
        CANNOT_EDIT,
    );
    setup.assert_untouched();
}

#[test]
fn plugin_file_outside_its_files_is_403() {
    let setup = Setup::new();
    for file in ["hello.php", "/etc/passwd", "akismet/missing.php"] {
        refused(
            &setup.save(Some(ADMIN), save_body("plugin", PLUGIN, file)),
            403,
            "bad_plugin_file_path",
            CANNOT_EDIT,
        );
    }
    // A plugin that is not installed is refused before its files are read.
    refused(
        &setup.save(
            Some(ADMIN),
            save_body("plugin", "acme/acme.php", "acme/acme.php"),
        ),
        404,
        "invalid_plugin",
        CANNOT_EDIT,
    );
    // A file of no plugin, located from the file: not found, then not installed.
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", "", "acme/gone.php")),
        404,
        "file_does_not_exist",
        "File does not exist! Please double check the name and try again.",
    );
    setup
        .world
        .helpers
        .plugin_files
        .borrow_mut()
        .push("loose.php".into());
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", "", "loose.php")),
        404,
        "invalid_plugin",
        CANNOT_EDIT,
    );
    // A listed file that is not on disk.
    setup
        .world
        .helpers
        .plugin_files
        .borrow_mut()
        .retain(|f| f != "akismet/readme.txt");
    refused(
        &setup.save(
            Some(ADMIN),
            save_body("plugin", PLUGIN, "akismet/readme.txt"),
        ),
        404,
        "file_does_not_exist",
        "File does not exist! Please double check the name and try again.",
    );
    setup.assert_untouched();
}

#[test]
fn no_plugin_installed_is_404() {
    let setup = Setup::new();
    setup.plugins().plugins.borrow_mut().clear();
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", "", PLUGIN)),
        404,
        "no_plugins",
        "No plugins are currently available.",
    );
    // A named plugin is checked against the installed ones first.
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", PLUGIN, PLUGIN)),
        404,
        "invalid_plugin",
        CANNOT_EDIT,
    );
    setup.assert_untouched();
}

#[test]
fn illegal_extension_is_403() {
    let setup = Setup::new();
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", PLUGIN, "akismet/data.exe")),
        403,
        "illegal_file_type",
        "Files of this type are not editable.",
    );
    setup.assert_untouched();
    // An allowed extension, compared lower-cased, reaches the editor.
    setup
        .plugins()
        .files_of
        .borrow_mut()
        .get_mut(PLUGIN)
        .unwrap()
        .push("akismet/NOTES.TXT".into());
    setup
        .world
        .helpers
        .plugin_files
        .borrow_mut()
        .push("akismet/NOTES.TXT".into());
    let saved = setup.save(
        Some(ADMIN),
        save_body("plugin", PLUGIN, "akismet/NOTES.TXT"),
    );
    assert_eq!(saved.status, 200, "{:?}", saved.body);
}

#[test]
fn saves_with_the_loopback_cookie() {
    let setup = Setup::new();
    *setup.world.loopback.cookie.borrow_mut() =
        Some(("wordpress_sec_abc".into(), "admin|1700|tok|hmac".into()));
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "functions.php"));
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        reply.body,
        Value::map([("message", s("File edited successfully."))])
    );
    let edits = setup.editor().edits.borrow();
    let (edit, cookie) = &edits[0];
    assert_eq!(edit.target, EditTarget::Theme(THEME.into()));
    assert_eq!(edit.file, "functions.php");
    assert_eq!(edit.new_content, "<?php\n// edited\n");
    assert_eq!(edit.nonce, "abc123");
    assert_eq!(
        cookie.as_ref().map(|(n, v)| (n.as_str(), v.as_str())),
        Some(("wordpress_sec_abc", "admin|1700|tok|hmac"))
    );
    assert_eq!(
        *setup.world.writes.runs.borrow(),
        vec![("file_editor".to_owned(), false)]
    );
    drop(edits);
    // No session to mint from: the editor is asked without a cookie.
    *setup.world.loopback.cookie.borrow_mut() = None;
    let plugin = setup.save(Some(ADMIN), save_body("plugin", PLUGIN, PLUGIN));
    assert_eq!(plugin.status, 200, "{:?}", plugin.body);
    let edits = setup.editor().edits.borrow();
    assert_eq!(edits[1].0.target, EditTarget::Plugin(PLUGIN.into()));
    assert_eq!(edits[1].1, None);
}

#[test]
fn empty_owner_resolves_but_fails_missing_theme_or_plugin_400() {
    let setup = Setup::new();
    // The active theme resolves the file; the editor is given the theme as sent, and refuses it.
    let theme = setup.save(Some(ADMIN), save_body("theme", "", "style.css"));
    assert_eq!(theme.status, 400, "{:?}", theme.body);
    assert_eq!(code(&theme), "missing_theme_or_plugin");
    assert_eq!(message(&theme), "");
    assert_eq!(notice(&theme), (s("missing_theme_or_plugin"), Value::Null));
    // The plugin is located from its file.
    let plugin = setup.save(Some(ADMIN), save_body("plugin", "", "akismet/readme.txt"));
    assert_eq!(plugin.status, 400, "{:?}", plugin.body);
    assert_eq!(code(&plugin), "missing_theme_or_plugin");
    let edits = setup.editor().edits.borrow();
    assert_eq!(edits[0].0.target, EditTarget::Theme(String::new()));
    assert_eq!(edits[1].0.target, EditTarget::Plugin(String::new()));
}

#[test]
fn php_error_answer_has_the_line_notice() {
    let setup = Setup::new();
    *setup.editor().fails.borrow_mut() = Some(EditError {
        code: "php_error".into(),
        message: "syntax error, unexpected end of file".into(),
        data: php_array(vec![
            ("type", PhpValue::Int(4)),
            ("file", php_str("x.php")),
            ("line", PhpValue::Int(3)),
        ]),
    });
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "functions.php"));
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(code(&reply), "php_error");
    assert_eq!(message(&reply), "syntax error, unexpected end of file");
    let answered = data(&reply);
    assert_eq!(answered.get("line"), Some(&Value::Int(3)));
    assert_eq!(answered.get("file"), Some(&s("x.php")));
    assert_eq!(answered.get("type"), Some(&Value::Int(4)));
    assert_eq!(
        notice(&reply),
        (
            s(
                "Your PHP code changes were not applied due to an error on line 3 of file x.php. Please fix and try saving again."
            ),
            s("syntax error, unexpected end of file"),
        )
    );
}

#[test]
fn not_writable_answer_has_the_permissions_notice() {
    let setup = Setup::new();
    *setup.editor().fails.borrow_mut() = Some(EditError {
        code: "file_not_writable".into(),
        message: String::new(),
        data: PhpValue::Null,
    });
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "style.css"));
    assert_eq!(reply.status, 400);
    assert_eq!(
        notice(&reply),
        (
            s(
                "You need to make this file writable before you can save your changes. See <a href=\"https://developer.wordpress.org/advanced-administration/server/file-permissions/\">Changing File Permissions</a> for more information."
            ),
            Value::Null,
        )
    );
}

#[test]
fn loopback_failure_code_comes_from_data_code() {
    let setup = Setup::new();
    *setup.editor().fails.borrow_mut() = Some(EditError {
        code: "loopback_request_failed".into(),
        message: "Unable to communicate back with site <b>to check</b> for fatal errors.".into(),
        data: php_array(vec![
            ("code", php_str("http_request_failed")),
            ("message", php_str("cURL error 7")),
        ]),
    });
    let reply = setup.save(Some(ADMIN), save_body("plugin", PLUGIN, PLUGIN));
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(code(&reply), "http_request_failed");
    let answered = data(&reply);
    assert_eq!(answered.get("code"), None, "data.code is the answer's code");
    assert_eq!(answered.get("message"), Some(&s("cURL error 7")));
    assert_eq!(
        notice(&reply).0,
        s("Unable to communicate back with site &lt;b&gt;to check&lt;/b&gt; for fatal errors.")
    );
    // A code that is not a string leaves the error's own, and is dropped from the data.
    *setup.editor().fails.borrow_mut() = Some(EditError {
        code: "loopback_request_failed".into(),
        message: "Unable.".into(),
        data: php_array(vec![
            ("code", PhpValue::Int(500)),
            ("status", PhpValue::Int(502)),
        ]),
    });
    let reply = setup.save(Some(ADMIN), save_body("plugin", PLUGIN, PLUGIN));
    assert_eq!(code(&reply), "loopback_request_failed");
    assert_eq!(reply.status, 502, "the error's own status is kept");
    assert_eq!(data(&reply).get("code"), None);
}

#[test]
fn nonce_failure_is_403() {
    let setup = Setup::new();
    *setup.editor().fails.borrow_mut() = Some(EditError {
        code: "nonce_failure".into(),
        message: "The link you followed has expired.".into(),
        data: PhpValue::Null,
    });
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "style.css"));
    refused(
        &reply,
        403,
        "nonce_failure",
        "The link you followed has expired.",
    );
    assert_eq!(
        notice(&reply),
        (s("The link you followed has expired."), Value::Null)
    );
    *setup.editor().fails.borrow_mut() = Some(EditError {
        code: "unauthorized".into(),
        message: "Sorry, you are not allowed to edit this file.".into(),
        data: PhpValue::Null,
    });
    assert_eq!(
        setup
            .save(Some(ADMIN), save_body("theme", THEME, "style.css"))
            .status,
        403
    );
}

#[test]
fn unbound_file_editor_is_501_file_editor() {
    let mut setup = Setup::new();
    setup.editor = None;
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "style.css"));
    assert_eq!(reply.status, 501, "{:?}", reply.body);
    assert_eq!(code(&reply), "ss_admin_unavailable");
    assert_eq!(data(&reply).get("area"), Some(&s("file-editor")));
    // The kind's area comes first.
    setup.themes = None;
    let reply = setup.save(Some(ADMIN), save_body("theme", THEME, "style.css"));
    assert_eq!(data(&reply).get("area"), Some(&s("themes")));
    setup.plugins = None;
    let reply = setup.save(Some(ADMIN), save_body("plugin", PLUGIN, PLUGIN));
    assert_eq!(data(&reply).get("area"), Some(&s("plugins")));
    // Authentication and the capability come before any area.
    assert_eq!(
        setup
            .save(Some(NOBODY), save_body("plugin", PLUGIN, PLUGIN))
            .status,
        403
    );
    setup.assert_untouched();
}

/// The `dismissed_wp_pointers` updates, as text.
fn pointer_updates(setup: &Setup) -> Vec<(u64, String)> {
    setup
        .world
        .meta
        .updates
        .borrow()
        .iter()
        .map(|(meta_type, user, key, value)| {
            assert_eq!(meta_type, "user");
            assert_eq!(key, b"dismissed_wp_pointers");
            let PhpValue::Str(value) = value else {
                panic!("a string");
            };
            (*user, String::from_utf8(value.clone()).unwrap())
        })
        .collect()
}

#[test]
fn warning_appends_once_and_answers_true() {
    let setup = Setup::new();
    setup.world.meta.stored.borrow_mut().insert(
        (ADMIN, b"dismissed_wp_pointers".to_vec()),
        php_str(",0,wp496_privacy"),
    );
    let reply = setup.warning(Some(ADMIN), "theme_editor_notice");
    assert_eq!(reply.status, 200);
    assert_eq!(reply.body, Value::map([("dismissed", Value::Bool(true))]));
    assert_eq!(
        pointer_updates(&setup),
        vec![(ADMIN, "wp496_privacy,theme_editor_notice".to_owned())]
    );
    // Already dismissed: nothing is written, the answer is the same.
    setup.world.meta.stored.borrow_mut().insert(
        (ADMIN, b"dismissed_wp_pointers".to_vec()),
        php_str("wp496_privacy,plugin_editor_notice"),
    );
    let again = setup.warning(Some(ADMIN), "plugin_editor_notice");
    assert_eq!(again.body, Value::map([("dismissed", Value::Bool(true))]));
    assert_eq!(pointer_updates(&setup).len(), 1);
    // The capability follows the pointer.
    setup.world.identity.grant(NOBODY, "edit_plugins");
    refused(
        &setup.warning(Some(NOBODY), "theme_editor_notice"),
        403,
        "unauthorized",
        "Sorry, you are not allowed to edit templates for this site.",
    );
    refused(
        &setup.warning(None, "plugin_editor_notice"),
        401,
        "rest_not_logged_in",
        "You are not currently logged in.",
    );
    assert_eq!(
        code(&setup.warning(Some(ADMIN), "dashboard_notice")),
        "rest_invalid_param"
    );
    assert_eq!(pointer_updates(&setup).len(), 1);
}

#[test]
fn warning_works_with_no_area_bound() {
    let mut setup = Setup::new();
    (setup.themes, setup.plugins, setup.editor) = (None, None, None);
    let reply = setup.warning(Some(ADMIN), "plugin_editor_notice");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(reply.body, Value::map([("dismissed", Value::Bool(true))]));
    assert_eq!(
        pointer_updates(&setup),
        vec![(ADMIN, "plugin_editor_notice".to_owned())]
    );
}

#[test]
fn empty_plugin_folder_is_404_before_the_port() {
    let setup = Setup::new();
    // `list_files()` lists an empty folder with its slash; it exists, but is no file.
    setup
        .plugins()
        .files_of
        .borrow_mut()
        .get_mut(PLUGIN)
        .unwrap()
        .push("akismet/empty/".into());
    setup
        .world
        .helpers
        .plugin_folders
        .borrow_mut()
        .push("akismet/empty/".into());
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", PLUGIN, "akismet/empty/")),
        404,
        "file_does_not_exist",
        "File does not exist! Please double check the name and try again.",
    );
    setup.assert_untouched();
}

#[test]
fn dotless_file_on_a_dotted_install_is_403() {
    let setup = Setup::new();
    *setup.world.helpers.plugin_dir.borrow_mut() = "/var/www/example.com/wp-content/plugins".into();
    setup
        .plugins()
        .files_of
        .borrow_mut()
        .get_mut(PLUGIN)
        .unwrap()
        .push("akismet/LICENSE".into());
    setup
        .world
        .helpers
        .plugin_files
        .borrow_mut()
        .push("akismet/LICENSE".into());
    // The extension is read from the whole path: `com/wp-content/plugins/akismet/license`.
    refused(
        &setup.save(Some(ADMIN), save_body("plugin", PLUGIN, "akismet/LICENSE")),
        403,
        "illegal_file_type",
        "Files of this type are not editable.",
    );
    setup.assert_untouched();
    // On a dotless install path a dotless file has no extension, and is edited.
    *setup.world.helpers.plugin_dir.borrow_mut() = "/var/www/wp-content/plugins".into();
    let saved = setup.save(Some(ADMIN), save_body("plugin", PLUGIN, "akismet/LICENSE"));
    assert_eq!(saved.status, 200, "{:?}", saved.body);
}

#[test]
fn loopback_cookie_is_minted_only_for_an_active_php_file() {
    let setup = Setup::new();
    setup.themes().install("parent", "Parent", false);
    setup.themes().install("other", "Other", false);
    for theme in ["parent", "other"] {
        setup.themes().editable.borrow_mut().insert(
            theme.into(),
            vec!["style.css".into(), "functions.php".into()],
        );
    }
    *setup.themes().template.borrow_mut() = "parent".into();
    let minted = |body: Value| {
        let before = setup.world.loopback.minted.get();
        let reply = setup.save(Some(ADMIN), body);
        assert_eq!(reply.status, 200, "{:?}", reply.body);
        setup.world.loopback.minted.get() - before
    };
    // No live scrape, so no cookie (and no `auth_cookie`): a non-PHP file, an inactive theme or plugin.
    assert_eq!(minted(save_body("theme", THEME, "style.css")), 0);
    assert_eq!(minted(save_body("theme", "other", "functions.php")), 0);
    assert_eq!(minted(save_body("plugin", PLUGIN, PLUGIN)), 0);
    assert_eq!(minted(save_body("plugin", PLUGIN, "akismet/readme.txt")), 0);
    // A PHP file of the active theme, its parent, or an active plugin.
    assert_eq!(minted(save_body("theme", THEME, "functions.php")), 1);
    assert_eq!(minted(save_body("theme", "parent", "functions.php")), 1);
    setup.plugins().active.borrow_mut().push(PLUGIN.into());
    assert_eq!(minted(save_body("plugin", PLUGIN, PLUGIN)), 1);
    assert_eq!(minted(save_body("plugin", PLUGIN, "akismet/readme.txt")), 0);
    assert_eq!(
        setup.editor().edits.borrow().len(),
        8,
        "every save reached the editor"
    );
}
