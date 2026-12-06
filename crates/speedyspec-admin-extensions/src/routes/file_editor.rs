//! The file editors' writes (`WP_REST_Admin_File_Editor_Controller`), both plain (R6):
//!
//! - `POST file-editor/save`: Update File, as `wp_ajax_edit_theme_plugin_file()`. The file is resolved first with the
//!   native page's rules (`_wp_admin_file_editor_native_resolve()`, ported here over `Themes`, `Plugins` and
//!   [`validate_file`]), so that a path that leaves its theme or plugin, a file outside the plugin's own files or an
//!   extension the editor may not change is refused before the editor is asked. Then `wp_edit_theme_plugin_file()`
//!   ([`FileEditor::edit`]) runs under the write runner, given the loopback cookie the [`crate::LoopbackCookies`]
//!   port mints (R7) only when the editor will scrape the file (a `.php` file of an active plugin, or of the active
//!   theme or its parent), as the reference mints it only on a live scrape. An error answers as `save_error()` does, with the notice of
//!   `wp_admin_file_editor_error_notice()`.
//! - `POST file-editor/warning`: "I understand", as `wp_ajax_dismiss_wp_pointer()` stores it in the user's
//!   `dismissed_wp_pointers`. No area is needed.
//!
//! The checks come in the reference's order: the arguments, as the REST server checks them; the signed-in user and
//! the kind's capability (`kind_capability()`); the kind's area (`themes` or `plugins`) and the file; then the
//! `file-editor` area and the write.
//!
//! Drifts from the reference, each only where a contract cannot answer: a theme's editable files are compared by
//! their paths relative to the theme's folder (the reference compares absolute paths, which agree), and a file of no
//! installed plugin skips the extension check (`wp_get_plugin_file_editable_extensions()` needs a validated plugin)
//! and answers `invalid_plugin` where the reference may first answer `illegal_file_type`. A theme file's `.php` is read
//! from the file itself, not the theme folder's absolute path (they differ only for a file named `php` in a folder
//! whose name ends with `.`).

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply, PlainRouteHandler};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_filesystem_contracts::{EditError, EditTarget, FileEdit};
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};
use speedyspec_wp_plugins_contracts::{PluginFile, Plugins};
use speedyspec_wp_themes_contracts::Themes;

use super::plugins::{Arg, ArgKind, Given, answered, check_args, dirname, string_param};
use crate::builders::INLINE_MARKUP;
use crate::paths::normalize_path;
use crate::value::{php_value, scalar_string};
use crate::{
    ExtError, ExtensionHelpers, ExtensionPorts, ExtensionPortsFactory, PHP_ERROR_CODE,
    PHP_EXCEPTION_CODE, check_capability, require, validate_file,
};

/// The write runner's prefix of the save's own failures (`file_editor_write_died`, `file_editor_write_failed`).
const PREFIX: &str = "file_editor";

/// `file-editor/save`'s arguments.
const SAVE_ARGS: [Arg; 6] = [
    Arg {
        name: "kind",
        kind: ArgKind::Enum(&["theme", "plugin"]),
        required: true,
    },
    Arg {
        name: "theme",
        kind: ArgKind::String,
        required: false,
    },
    Arg {
        name: "plugin",
        kind: ArgKind::String,
        required: false,
    },
    Arg {
        name: "file",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "newcontent",
        kind: ArgKind::String,
        required: true,
    },
    Arg {
        name: "nonce",
        kind: ArgKind::String,
        required: true,
    },
];

/// `file-editor/warning`'s argument.
const WARNING_ARGS: [Arg; 1] = [Arg {
    name: "pointer",
    kind: ArgKind::Enum(&["theme_editor_notice", "plugin_editor_notice"]),
    required: true,
}];

/// The text of a file the editors refuse.
const CANNOT_EDIT: &str = "Sorry, that file cannot be edited.";

/// The text of a theme that is not installed.
const NO_THEME: &str = "The requested theme does not exist.";

/// The user meta of the dismissed pointers.
const DISMISSED_POINTERS: &str = "dismissed_wp_pointers";

/// The handler of `ss-admin-api/file-editor-save`.
pub(crate) struct SaveRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for SaveRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        Ok(answered(&p, Given::Checked(save_item(&p, call))))
    }
}

/// The handler of `ss-admin-api/file-editor-warning`.
pub(crate) struct WarningRoute {
    pub ports: ExtensionPortsFactory,
}

impl PlainRouteHandler for WarningRoute {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        Ok(answered(&p, Given::Checked(dismiss_warning(&p, call))))
    }
}

/// `kind_capability()`: `edit_themes` for a theme's file, `edit_plugins` for a plugin's, `unauthorized` (403)
/// without it; 401 for no user.
fn kind_capability(p: &ExtensionPorts, user: Option<u64>, theme: bool) -> Result<(), ExtError> {
    let (cap, message) = if theme {
        (
            "edit_themes",
            "Sorry, you are not allowed to edit templates for this site.",
        )
    } else {
        (
            "edit_plugins",
            "Sorry, you are not allowed to edit plugins for this site.",
        )
    };
    check_capability(p, user, cap, &[], message, "unauthorized")
}

/// `save_permissions_check()` then `save_item()`.
fn save_item(p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
    let h = p.helpers.as_ref();
    check_args(p, call, &SAVE_ARGS)?;
    let theme = string_param(call, "kind", "") == "theme";
    kind_capability(p, call.user.filter(|u| *u > 0), theme)?;
    let owner = string_param(call, if theme { "theme" } else { "plugin" }, "");
    let file = string_param(call, "file", "");
    // Whether the editor will scrape the file through the loopback (its `$is_active && 'php' === $extension`), read
    // only once the file resolves.
    let scraped: Box<dyn Fn() -> bool + '_> = if theme {
        // The theme's name and the file are checked before the `themes` area: they need no port.
        check_theme_paths(h, &owner, &file).map_err(|error| error.text(h))?;
        let themes = require(&p.themes, "themes")?.clone();
        resolve_theme(h, themes.as_ref(), &owner, &file).map_err(|error| error.text(h))?;
        let (owner, php) = (owner.clone(), is_php(&file));
        Box::new(move || {
            php && !owner.is_empty() && (themes.stylesheet() == owner || themes.template() == owner)
        })
    } else {
        let plugins = require(&p.plugins, "plugins")?.clone();
        let plugin =
            resolve_plugin(h, plugins.as_ref(), &owner, &file).map_err(|error| error.text(h))?;
        let php = is_php(&format!("{}/{file}", h.plugin_dir()));
        let named = !owner.is_empty();
        Box::new(move || php && named && plugins.is_active(&plugin))
    };
    let editor = require(&p.file_editor, "file-editor")?.clone();
    // `wp_edit_theme_plugin_file()` is given the request's fields as sent: the owner too, even when empty.
    let edit = FileEdit {
        target: if theme {
            EditTarget::Theme(owner)
        } else {
            EditTarget::Plugin(owner)
        },
        file,
        new_content: string_param(call, "newcontent", ""),
        nonce: string_param(call, "nonce", ""),
    };
    let result = p.writes.run(PREFIX, false, &mut || {
        // The cookie is minted only for a save the editor scrapes, as the reference mints it on the first scrape.
        let loopback = if scraped() { p.loopback.mint() } else { None };
        editor
            .edit(&edit, loopback.as_ref())
            .map(|()| Value::Null)
            .map_err(edit_error)
    });
    match result {
        Ok(_) => Ok(AdminReply::ok(Value::map([(
            "message",
            Value::from(h.translate("File edited successfully.", None)),
        )]))),
        Err(error) => Err(save_error(h, error)),
    }
}

/// The editor's `WP_Error`, its data as `(array) $error->get_error_data()` reads it; a PHP throwable that escaped
/// the editor stays one, for the write runner to answer as a failed write.
fn edit_error(error: EditError) -> ExtError {
    match error.code.as_str() {
        PHP_ERROR_CODE => ExtError::php_error(error.message),
        PHP_EXCEPTION_CODE => ExtError::php_exception(error.message),
        _ => ExtError {
            code: error.code,
            message: error.message,
            status: None,
            data: Box::new(array_cast(&error.data)),
        },
    }
}

/// `(array) $value`: an array's or object's entries, `null` empty, any other value as `[0 => $value]`.
fn array_cast(value: &PhpValue) -> IndexMap<String, Value> {
    match value {
        PhpValue::Null => IndexMap::new(),
        PhpValue::Array(entries)
        | PhpValue::Object {
            properties: entries,
            ..
        } => entries
            .iter()
            .map(|(key, value)| {
                let key = match key {
                    PhpKey::Int(i) => i.to_string(),
                    PhpKey::Str(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                };
                (key, php_value(value))
            })
            .collect(),
        other => IndexMap::from([("0".to_owned(), php_value(other))]),
    }
}

/// `save_error()`: the error's data with its `code` taken out (a non-empty string `code` becomes the answer's code),
/// its status (403 for `unauthorized` and `nonce_failure`, else 400, when the data has none) and the `notice`.
fn save_error(h: &dyn ExtensionHelpers, error: ExtError) -> ExtError {
    let ExtError {
        code,
        message,
        status,
        data,
    } = error;
    let mut data = *data;
    let code = match data.shift_remove("code") {
        Some(Value::String(given)) if !given.is_empty() => given,
        _ => code,
    };
    let mut answer = ExtError::from_data(&code, message, data);
    answer.status = status.or(answer.status).or(Some(
        if matches!(code.as_str(), "unauthorized" | "nonce_failure") {
            403
        } else {
            400
        },
    ));
    let notice = error_notice(h, &answer);
    answer.with("notice", notice)
}

/// `wp_admin_file_editor_error_notice()`: `{markup, message}`, the PHP error's text with its line and file (its
/// message apart), the not-writable text, or the message (the code without one), escaped.
fn error_notice(h: &dyn ExtensionHelpers, error: &ExtError) -> Value {
    let (markup, message) = match error.code.as_str() {
        "php_error" => {
            let scalar = |key: &str| {
                error
                    .data
                    .get(key)
                    .and_then(scalar_string)
                    .unwrap_or_default()
            };
            let markup = positional(
                &h.translate(
                    "Your PHP code changes were not applied due to an error on line %1$s of file %2$s. Please fix and try saving again.",
                    None,
                ),
                &[&h.esc_html(&scalar("line")), &h.esc_html(&scalar("file"))],
            );
            (markup, Value::from(error.message.as_str()))
        }
        "file_not_writable" => (h.kses(&not_writable_text(h), &INLINE_MARKUP), Value::Null),
        _ => {
            let text = if error.message.is_empty() {
                &error.code
            } else {
                &error.message
            };
            (h.esc_html(text), Value::Null)
        }
    };
    Value::map([("markup", Value::from(markup)), ("message", message)])
}

/// `_wp_admin_file_editor_not_writable_text()`.
fn not_writable_text(h: &dyn ExtensionHelpers) -> String {
    positional(
        &h.translate(
            "You need to make this file writable before you can save your changes. See <a href=\"%s\">Changing File Permissions</a> for more information.",
            None,
        ),
        &[&h.translate(
            "https://developer.wordpress.org/advanced-administration/server/file-permissions/",
            None,
        )],
    )
}

/// `sprintf()` of `%s` and `%N$s` placeholders, in one pass (an argument's own `%` is never read as one).
fn positional(format: &str, args: &[&str]) -> String {
    let mut out = String::with_capacity(format.len());
    let mut next = 0;
    let mut rest = format;
    while let Some(at) = rest.find('%') {
        out.push_str(&rest[..at]);
        let spec = &rest[at + 1..];
        if let Some(after) = spec.strip_prefix('%') {
            out.push('%');
            rest = after;
            continue;
        }
        if let Some(after) = spec.strip_prefix('s') {
            out.push_str(args.get(next).copied().unwrap_or_default());
            next += 1;
            rest = after;
            continue;
        }
        let digits = spec.bytes().take_while(u8::is_ascii_digit).count();
        if digits > 0
            && let Some(after) = spec[digits..].strip_prefix("$s")
            && let Ok(index) = spec[..digits].parse::<usize>()
        {
            out.push_str(args.get(index.wrapping_sub(1)).copied().unwrap_or_default());
            rest = after;
            continue;
        }
        out.push('%');
        rest = spec;
    }
    out.push_str(rest);
    out
}

/// The first part of `_wp_admin_file_editor_native_resolve( 'theme', … )`: the theme's name and the file checked by
/// [`validate_file`] before the theme is read (`non_existent_theme`, 404; `disallowed_theme_file`, 403). It needs no
/// port, so it runs before the `themes` area is required.
fn check_theme_paths(h: &dyn ExtensionHelpers, owner: &str, file: &str) -> Result<(), ExtError> {
    let t = |text: &str| h.translate(text, None);
    if !owner.is_empty() && validate_file(owner, &[]) != 0 {
        return Err(ExtError::new("non_existent_theme", t(NO_THEME), 404));
    }
    if validate_file(file, &[]) != 0 {
        return Err(ExtError::new("disallowed_theme_file", t(CANNOT_EDIT), 403));
    }
    Ok(())
}

/// The rest of `_wp_admin_file_editor_native_resolve( 'theme', … )`, after [`check_theme_paths`]:
/// `wp_admin_resolve_theme_editor_file()`.
fn resolve_theme(
    h: &dyn ExtensionHelpers,
    themes: &dyn Themes,
    owner: &str,
    file: &str,
) -> Result<(), ExtError> {
    let t = |text: &str| h.translate(text, None);
    let disallowed = || ExtError::new("disallowed_theme_file", t(CANNOT_EDIT), 403);
    let stylesheet = if owner.is_empty() {
        themes.stylesheet()
    } else {
        owner.to_owned()
    };
    let Some(theme) = themes.get(&stylesheet) else {
        return Err(ExtError::new("non_existent_theme", t(NO_THEME), 404));
    };
    if let Some(error) = theme
        .errors
        .filter(|error| error.code == "theme_no_stylesheet")
    {
        return Err(ExtError::new(
            "theme_no_stylesheet",
            format!("{} {}", t(NO_THEME), error.message),
            404,
        ));
    }
    let allowed = themes.editable_files(&stylesheet);
    // Without a name the file is `style.css`, which opens nothing when the theme has none (code 3).
    let relative = if file.is_empty() { "style.css" } else { file };
    if file.is_empty() && !allowed.iter().any(|f| f == "style.css") {
        return Err(disallowed());
    }
    // As `validate_file_to_edit()`: codes 1 and 3 refuse; code 2 does not.
    if matches!(validate_file(relative, &allowed), 1 | 3) {
        return Err(disallowed());
    }
    Ok(())
}

/// `_wp_admin_file_editor_native_resolve( 'plugin', … )`: a named plugin must be installed; then
/// `wp_admin_resolve_plugin_editor_file()` (the plugin located from the file when not named, the file checked
/// against the plugin's files, on disk, and of an editable extension); a plugin that is not installed is refused last.
fn resolve_plugin(
    h: &dyn ExtensionHelpers,
    plugins: &dyn Plugins,
    owner: &str,
    file: &str,
) -> Result<PluginFile, ExtError> {
    let t = |text: &str| h.translate(text, None);
    let not_installed = || ExtError::new("invalid_plugin", t(CANNOT_EDIT), 404);
    let installed: Vec<String> = plugins.all().into_iter().map(|data| data.file).collect();
    if !owner.is_empty() && !installed.iter().any(|f| f == owner) {
        return Err(not_installed());
    }
    if installed.is_empty() {
        return Err(ExtError::new(
            "no_plugins",
            t("No plugins are currently available."),
            404,
        ));
    }
    let plugin = if !owner.is_empty() {
        owner.to_owned()
    } else if file.is_empty() {
        installed[0].clone()
    } else {
        // Locate the plugin of the file; else the file is taken as the plugin.
        let file_dirname = dirname(file);
        installed
            .iter()
            .find(|candidate| {
                candidate.as_str() == file
                    || (file_dirname != "." && dirname(candidate) == file_dirname)
            })
            .cloned()
            .unwrap_or_else(|| file.to_owned())
    };
    let validated = installed
        .contains(&plugin)
        .then(|| plugins.validate(&plugin).ok())
        .flatten();
    // `get_plugin_files()` of a file that is no plugin's starts with the file itself, as `plugin_basename()` reads it.
    let plugin_files = match &validated {
        Some(valid) => plugins.files(valid),
        None => vec![plugin_basename(&plugin)],
    };
    let file = if file.is_empty() {
        plugin_files.first().cloned().unwrap_or_default()
    } else {
        file.to_owned()
    };
    // As `validate_file_to_edit()`: codes 1 and 3 refuse; code 2 leaves no file, which is not found.
    let code = validate_file(&file, &plugin_files);
    if matches!(code, 1 | 3) {
        return Err(ExtError::new("bad_plugin_file_path", t(CANNOT_EDIT), 403));
    }
    let extensions = validated
        .as_ref()
        .map(|valid| plugins.editable_extensions(valid));
    if code == 2 || !h.plugin_is_file(&file) {
        return Err(ExtError::new(
            "file_does_not_exist",
            t("File does not exist! Please double check the name and try again."),
            404,
        ));
    }
    let (Some(extensions), Some(validated)) = (extensions, validated) else {
        return Err(not_installed());
    };
    // `preg_match( '/\.([^.]+)$/', WP_PLUGIN_DIR . '/' . $file )`: of the whole path, so a dotless file on a dotted
    // install path has the path's "extension".
    if let Some(extension) = extension(&format!("{}/{file}", h.plugin_dir()))
        && !extensions.contains(&extension)
    {
        return Err(ExtError::new(
            "illegal_file_type",
            t("Files of this type are not editable."),
            403,
        ));
    }
    Ok(validated)
}

/// `preg_match( '/\.([^.]+)$/', $path )`, lower-cased: what follows the last `.`, when anything does.
fn extension(path: &str) -> Option<String> {
    path.rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| !extension.is_empty())
        .map(str::to_lowercase)
}

/// `'php' === $extension` of the edited file's path.
fn is_php(path: &str) -> bool {
    extension(path).as_deref() == Some("php")
}

/// `plugin_basename( WP_PLUGIN_DIR . "/$file" )`: the path normalized, relative to the plugins folder, without
/// surrounding slashes.
fn plugin_basename(file: &str) -> String {
    const ROOT: &str = "/plugins/";
    let joined = normalize_path(&format!("{ROOT}{file}"));
    joined
        .strip_prefix(ROOT)
        .unwrap_or(&joined)
        .trim_matches('/')
        .to_owned()
}

/// `warning_permissions_check()` then `dismiss_warning()`: the pointer added once to the user's
/// `dismissed_wp_pointers` (`array_filter( explode( ',', … ) )`, joined with `,`); always `{dismissed: true}`, as the
/// reference answers whatever `update_user_meta()` gives.
fn dismiss_warning(p: &ExtensionPorts, call: &AdminCall) -> Result<AdminReply, ExtError> {
    check_args(p, call, &WARNING_ARGS)?;
    let pointer = string_param(call, "pointer", "");
    let user = call.user.filter(|u| *u > 0);
    kind_capability(p, user, pointer == "theme_editor_notice")?;
    // `get_current_user_id()`: the signed-in user the capability was checked for.
    let current = ObjectId(user.unwrap_or_default());
    let user_meta = MetaType::new("user").expect("the user meta type has a name");
    let key = MetaKey::from(DISMISSED_POINTERS);
    let stored = p
        .meta
        .get(&user_meta, current, Some(&key), true)
        .map(|value| string_cast(&value))
        .unwrap_or_default();
    let mut dismissed: Vec<&[u8]> = stored
        .split(|b| *b == b',')
        .filter(|item| !item.is_empty() && *item != b"0")
        .collect();
    if !dismissed.contains(&pointer.as_bytes()) {
        dismissed.push(pointer.as_bytes());
        let joined = dismissed.join(&b","[..]);
        // The reference answers the same whether or not the meta is stored.
        let _ = p
            .meta
            .update(&user_meta, current, &key, PhpValue::Str(joined), None);
    }
    Ok(AdminReply::ok(Value::map([(
        "dismissed",
        Value::Bool(true),
    )])))
}

/// `(string) $value` of a meta value: a string's bytes, a number's digits, `true` as `1`, anything else empty.
fn string_cast(value: &PhpValue) -> Vec<u8> {
    match value {
        PhpValue::Str(bytes) => bytes.clone(),
        other => scalar_string(&php_value(other))
            .unwrap_or_default()
            .into_bytes(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn positional_placeholders_in_one_pass() {
        assert_eq!(
            positional("line %1$s of %2$s", &["%2$s", "x.php"]),
            "line %2$s of x.php"
        );
        assert_eq!(positional("<a href=\"%s\">", &["u"]), "<a href=\"u\">");
        assert_eq!(positional("100%% %s", &["done"]), "100% done");
    }

    #[test]
    fn plugin_basename_as_php() {
        assert_eq!(plugin_basename("/etc/passwd"), "etc/passwd");
        assert_eq!(plugin_basename("./akismet.php"), "./akismet.php");
        assert_eq!(plugin_basename("acme\\x.php"), "acme/x.php");
    }
}
