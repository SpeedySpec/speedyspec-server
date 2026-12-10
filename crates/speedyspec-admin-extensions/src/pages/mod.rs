//! The data of the core extension pages, as the router reads a page's data: `themes.php` (`_wp_admin_themes_page_data()`,
//! `wp-includes/admin/themes-page.php`) and `theme-install.php` (`_wp_admin_theme_install_page_data()`,
//! `wp-includes/admin/theme-install-page.php`).
//!
//! R12: Rust registers only each page's data, as a [`PageData::Source`]; PHP still registers the page itself (title,
//! capability, help tabs, screen callbacks) from `wp-includes/admin/core-pages.php` without a `data_callback`, and
//! keeps this data. A PHP registration that brings a `data_callback` replaces it, so a plugin can override it. The
//! page registered here holds only what the registry needs (the reference's path, English title, capability and
//! component), for the PHP registration to replace.
//!
//! Patterns: Adapter ([`ThemesPage`], [`ThemeInstallPage`]: a page's data builder as the router's
//! `PageDataSource`); the builders read through [`ExtensionPorts`] (Service Locator, optional), and an unbound area
//! answers its part empty with `unavailable`, as any read.

mod theme_install;
mod themes;

use std::rc::Rc;

use speedyspec_admin::parse_query;
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminPage, AdminPath, AdminReply, ComponentId, PageData, PageDataSource,
    PageRegistry,
};
use speedyspec_operation_contracts::Value;

pub use theme_install::theme_install_page;
pub use themes::themes_page;

use crate::value::scalar_string;
use crate::{ExtError, ExtensionPorts, ExtensionPortsFactory, failed};

/// What a page's data builder answers: the page's data, or where the classic screen redirects
/// (`WP_Admin_Page_Redirect`, a path relative to the admin).
#[derive(Clone, Debug, PartialEq)]
pub enum PageAnswer {
    Data(Value),
    Redirect(String),
}

impl PageAnswer {
    /// The reply the router reads: the data (200), or a redirect as `WP_Admin_Page_Redirect` answers it (303
    /// `{redirect, location: null}`).
    fn reply(self) -> AdminReply {
        match self {
            PageAnswer::Data(data) => AdminReply::ok(data),
            PageAnswer::Redirect(to) => AdminReply {
                status: 303,
                body: Value::map([("redirect", Value::from(to)), ("location", Value::Null)]),
                headers: Vec::new(),
            },
        }
    }
}

/// A build that failed (a hook or helper threw or died): the router answers the page with no data, as for a PHP data
/// callback that failed.
fn no_data(error: ExtError) -> AdminError {
    AdminError::Handler {
        code: error.code,
        message: error.message,
        status: error.status.unwrap_or(500),
    }
}

/// `{"failed": true}`: what a page's data callback answers when its screen could not be prepared.
pub(crate) fn failed_page() -> Value {
    Value::map([("failed", Value::Bool(true))])
}

/// `_wp_admin_links_request_query( $request )` read as `_wp_admin_comments_scalar_query()` reads it: the arguments of
/// the query of the router's `path` (the query's `path` before the route's, as `WP_REST_Request` orders them), as
/// `wp_parse_str()` gives them after its `wp_parse_str` filter, in their order, without what is not a scalar.
///
/// Drift: the filter gets the scalar arguments only (an array argument, `a[]=1`, is not parsed into the operation
/// value it is given; the scalar query drops it afterwards in the reference too). A filter that fails fails the read.
pub fn page_query(p: &ExtensionPorts, call: &AdminCall) -> Result<Vec<(String, String)>, ExtError> {
    let parsed = Value::Map(
        parsed_path_query(call)
            .into_iter()
            .map(|(key, value)| (key, Value::from(value)))
            .collect(),
    );
    let filtered = p
        .hooks
        .apply_filters("wp_parse_str", &[parsed])
        .map_err(|failure| failed(p, failure))?;
    let entries: Vec<(String, Value)> = match filtered {
        Value::Map(map) => map.into_iter().collect(),
        Value::List(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, value)| (i.to_string(), value))
            .collect(),
        _ => Vec::new(),
    };
    Ok(entries
        .into_iter()
        .filter(|(key, _)| !key.is_empty())
        .filter_map(|(key, value)| scalar_string(&value).map(|text| (key, text)))
        .collect())
}

/// `parse_str()` of the query of the router's `path`: its scalar arguments, in order.
fn parsed_path_query(call: &AdminCall) -> Vec<(String, String)> {
    let path = match call
        .query
        .get("path")
        .or_else(|| call.path_params.get("path"))
    {
        Some(Value::String(path)) => path.clone(),
        Some(Value::Binary(bytes)) => String::from_utf8_lossy(bytes).into_owned(),
        _ => return Vec::new(),
    };
    // `wp_parse_url( $path, PHP_URL_QUERY )`: after the `?`, before the fragment.
    let path = path
        .split_once('#')
        .map_or(path.as_str(), |(before, _)| before);
    let Some((_, query)) = path.split_once('?') else {
        return Vec::new();
    };
    parse_query(query)
        .into_iter()
        .filter_map(|(key, value)| Some((key, value?)))
        .collect()
}

/// The data of `themes.php` (`_wp_admin_themes_page_data()`), over the request's ports.
pub struct ThemesPage {
    pub ports: ExtensionPortsFactory,
}

impl PageDataSource for ThemesPage {
    fn data(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        page_query(&ports, call)
            .and_then(|query| themes_page(&ports, &query))
            .map(|data| PageAnswer::Data(data).reply())
            .map_err(no_data)
    }
}

/// The data of `theme-install.php` (`_wp_admin_theme_install_page_data()`), over the request's ports.
pub struct ThemeInstallPage {
    pub ports: ExtensionPortsFactory,
}

impl PageDataSource for ThemeInstallPage {
    fn data(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        page_query(&ports, call)
            .and_then(|query| theme_install_page(&ports, &query))
            .map(PageAnswer::reply)
            .map_err(no_data)
    }
}

/// Registers the data of `themes.php` and `theme-install.php` (R12).
pub(crate) fn register_page_data(pages: &dyn PageRegistry, ports: &ExtensionPortsFactory) {
    let themes = ThemesPage {
        ports: ports.clone(),
    };
    register_data(
        pages,
        ("themes.php", "Themes", "switch_themes", "core/themes"),
        Rc::new(themes),
    );
    let theme_install = ThemeInstallPage {
        ports: ports.clone(),
    };
    register_data(
        pages,
        (
            "theme-install.php",
            "Add Themes",
            "install_themes",
            "core/theme-install",
        ),
        Rc::new(theme_install),
    );
}

/// Registers `source` as the data of the core page `(path, title, capability, component)`: only what the registry
/// needs, for PHP's registration of the page to replace. The title stays English: registrars run as the request
/// starts, before `init` loads translations, and `_wp_admin_register_core_pages()` registers the page again on `init`
/// with its `__()` title, which replaces this one and keeps the data (R12).
fn register_data(
    pages: &dyn PageRegistry,
    (path, title, capability, component): (&str, &str, &str, &str),
    source: Rc<dyn PageDataSource>,
) {
    // The registry accepts every page.
    let _ = pages.register(AdminPage {
        path: AdminPath::new(path).expect("the core page paths are valid"),
        title: title.into(),
        capability: capability.into(),
        capability_filter: None,
        component: ComponentId::new(component).expect("the core components are valid"),
        module: None,
        menu: None,
        menu_current: None,
        text_domains: vec!["default".into()],
        script_translations: Vec::new(),
        parts: Vec::new(),
        data: PageData::Source(source),
        writes: Vec::new(),
        legacy_queries: Vec::new(),
        screen_setup: None,
        screen_scripts: None,
        screen_render: None,
    });
}
