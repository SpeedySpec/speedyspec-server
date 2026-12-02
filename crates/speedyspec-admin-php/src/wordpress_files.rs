//! WordPress's own PHP files the classic menu needs, loaded from the release as `wp_admin_load_classic_menu()`
//! loads them (the menu files there `require_once ABSPATH . WPINC . '/admin/menu-functions.php'`): WordPress's
//! functions, kept as WordPress declares them, so plugins can `remove_action()` them by name.

use speedyspec_php::native::NativeError;

use crate::wp::constant;

/// `wp-includes/admin/menu-functions.php`: `_add_themes_utility_last()`, `_add_plugin_file_editor_to_tools()`,
/// `add_cssclass()` and `add_menu_classes()`.
pub(crate) const MENU_FUNCTIONS: &str = "admin/menu-functions.php";

/// A PHP single-quoted string literal of `text`.
fn quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `require_once ABSPATH . WPINC . '/' . $file`, as `Php::require` loads a file. A release without `ABSPATH`,
/// `WPINC` or the file is an error: the menu cannot be built as WordPress builds it.
pub(crate) fn require_wpinc(file: &str) -> Result<(), NativeError> {
    let (Some(abspath), Some(wpinc)) = (constant("ABSPATH"), constant("WPINC")) else {
        return Err(NativeError::throw(
            "Error",
            format!("SpeedySpec admin: ABSPATH and WPINC must be defined to load {file}."),
        ));
    };
    let path = format!("{abspath}{wpinc}/{file}");
    if path.contains('\0') {
        return Err(NativeError::throw(
            "Error",
            "a NUL byte in a file path".to_owned(),
        ));
    }
    if !std::path::Path::new(&path).is_file() {
        return Err(NativeError::throw(
            "Error",
            format!("SpeedySpec admin: the WordPress release has no {path}."),
        ));
    }
    speedyspec_php::eval(&path, &format!("require_once {};", quote(&path)))
        .map(|_| ())
        .map_err(|error| NativeError::throw("Error", error.to_string()))
}
