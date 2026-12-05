//! `WP_Admin_Page_Redirect`: what a page's `data_callback` returns in place of its data to send the admin site to
//! another page, declared natively as the reference's `class-wp-admin-page-redirect.php` declares it.

use ext_php_rs::builders::ClassBuilder;
use ext_php_rs::class::RegisteredClass;
use ext_php_rs::exception::{PhpException, PhpResult};
use ext_php_rs::flags::ClassFlags;
use ext_php_rs::prelude::*;
use ext_php_rs::types::{ZendStr, Zval};
use ext_php_rs::zend::ClassEntry;
use speedyspec_admin::safe_admin_path_bytes;

/// `final class WP_Admin_Page_Redirect`: a native page's data callback's way to send the admin site to another page.
///
/// A classic screen may redirect on its GET (the Edit Comment screen, for a comment that no longer exists, say). A
/// data callback that returns this object in place of its data makes the router answer the page with the redirect
/// target and no data. The path is relative to the admin, see `wp_admin_redirect_target()`.
#[php_class]
#[php(name = "WP_Admin_Page_Redirect")]
#[php(flags = ClassFlags::Final)]
pub struct PhpAdminPageRedirect {
    /// The safe admin path, as bytes: a PHP string need not be UTF-8.
    path: Vec<u8>,
}

/// `new $class( $message )`, or a plain `Exception` when the class is not declared.
fn thrown(class: &str, message: &str) -> PhpException {
    match ClassEntry::try_find(class) {
        Some(class) => PhpException::new(message.into(), 0, class),
        None => PhpException::from_message(message.into()),
    }
}

#[php_impl]
impl PhpAdminPageRedirect {
    /// `new WP_Admin_Page_Redirect( string $path )`: the path relative to the admin, with its query and fragment
    /// (`edit-comments.php?p=3#comment-4`; empty for the Dashboard), its dot segments resolved.
    ///
    /// Throws `InvalidArgumentException` when the path is not a safe admin path: one that could lead out of the admin
    /// or to another host.
    pub fn __construct(path: &Zval) -> PhpResult<Self> {
        // The bytes of the string, which need not be UTF-8.
        let Some(path) = path.zend_str() else {
            return Err(thrown(
                "TypeError",
                "WP_Admin_Page_Redirect::__construct(): Argument #1 ($path) must be of type string",
            ));
        };
        match safe_admin_path_bytes(path.as_bytes()) {
            Some(path) => Ok(PhpAdminPageRedirect { path }),
            None => Err(thrown(
                "InvalidArgumentException",
                "An admin page redirect needs a path relative to the admin that stays in it.",
            )),
        }
    }

    /// `get_path()`: the path relative to the admin, with its query and fragment.
    #[php(name = "get_path")]
    pub fn path(&self) -> Zval {
        let mut value = Zval::new();
        value.set_zend_string(ZendStr::new(&self.path, false));
        value
    }
}

/// Registers the class at module startup, as `ModuleBuilder::class` does.
pub(crate) fn register_classes() -> Result<(), String> {
    let mut builder = ClassBuilder::new(PhpAdminPageRedirect::CLASS_NAME);
    for (method, flags) in PhpAdminPageRedirect::method_builders() {
        builder = builder.method(method, flags);
    }
    builder
        .flags(PhpAdminPageRedirect::FLAGS)
        .object_override::<PhpAdminPageRedirect>()
        .registration(|ce, arg_info| {
            PhpAdminPageRedirect::get_metadata().set_ce(ce);
            PhpAdminPageRedirect::get_metadata().set_arg_info(arg_info);
        })
        .docs(PhpAdminPageRedirect::DOC_COMMENTS)
        .register()
        .map_err(|e| {
            format!(
                "registering {} failed: {e}",
                PhpAdminPageRedirect::CLASS_NAME
            )
        })
}
