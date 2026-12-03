//! The classic admin's menu and page globals behind the `ClassicAdmin` port: page hooks, access
//! (`user_can_access_admin_page()` and `wp_admin_page_exists()` in Rust, over the menu globals and
//! `current_user_can()`), the page's title and parent, and the classic screens the router resolves
//! (`wp_admin_resolve_legacy_page()`, `_wp_admin_importer_screen()`), as the detached admin defines them.
//!
//! Every method builds the classic menu first ([`ClassicMenu::load`]) and puts back the screen globals it sets
//! ([`RequestGlobals`], Memento).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use speedyspec_admin_contracts::{AdminContext, AdminPath, ClassicAdmin, ScreenEntry};
use speedyspec_hooks::{Key, Value};
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_php::native::NativeError;

use crate::classic_menu::{ClassicMenu, RequestGlobals, parse_label};
use crate::menu_functions::{
    get_admin_page_parent, get_plugin_page_hook, get_plugin_page_hookname,
};
use crate::php_array::{field, get, global_items, items, key_of, key_of_str};
use crate::wp::{
    QueryValue, call, constant, current_user_can, current_user_id, empty, error_log,
    html_entity_decode, parse_query, php_int, query_text, same_string, text_of, translate, truthy,
};

/// The `ClassicAdmin` port over WordPress's menu globals.
#[derive(Clone)]
pub struct PhpClassicAdmin {
    menu: ClassicMenu,
}

impl PhpClassicAdmin {
    pub(crate) fn new(menu: ClassicMenu) -> Self {
        PhpClassicAdmin { menu }
    }

    /// Builds the classic menu; `false` (and a log line) when it failed.
    fn load(&self) -> bool {
        match self.menu.load() {
            Ok(()) => true,
            Err(error) => {
                error_log(&format!(
                    "SpeedySpec admin: the classic menu failed: {error}"
                ));
                false
            }
        }
    }
}

/// A failed PHP call answers as the check that grants nothing would: logged, then `default`.
fn or_log<T>(result: Result<T, NativeError>, what: &str, default: T) -> T {
    result.unwrap_or_else(|error| {
        error_log(&format!("SpeedySpec admin: {what} failed: {error:?}"));
        default
    })
}

/// `$GLOBALS[$name]`, when set and not null.
fn global(name: &str) -> Option<Value> {
    speedyspec_php::global(name).filter(|v| !matches!(v, Value::Null))
}

/// `isset( $array[$key] )`.
fn isset(items: &[(Key, Value)], key: &str) -> bool {
    get(items, &key_of_str(key)).is_some_and(|v| !matches!(v, Value::Null))
}

/// `isset( $array[$outer][$inner] )`.
fn isset2(items: &[(Key, Value)], outer: &str, inner: &str) -> bool {
    match get(items, &key_of_str(outer)) {
        Some(Value::Array(nested)) => isset(nested, inner),
        _ => false,
    }
}

/// Whether any `$array[*][$inner]` is set.
fn isset_any(items: &[(Key, Value)], inner: &str) -> bool {
    items
        .iter()
        .any(|(_, nested)| matches!(nested, Value::Array(nested) if isset(nested, inner)))
}

/// `$plugin_page`, when set.
fn plugin_page() -> Option<String> {
    global("plugin_page").map(|v| text_of(&v))
}

/// `wp_admin_page_exists()`.
pub(crate) fn wp_admin_page_exists() -> Result<bool, NativeError> {
    let Some(plugin_page) = plugin_page() else {
        return Ok(true);
    };
    let hookname = get_plugin_page_hookname(&plugin_page, &get_admin_page_parent("")?)?;
    Ok(isset(&global_items("_registered_pages"), &hookname)
        || isset(&global_items("_wp_menu_nopriv"), &plugin_page)
        || isset(&global_items("_wp_nopriv_pages"), &plugin_page)
        || isset_any(&global_items("_wp_submenu_nopriv"), &plugin_page))
}

/// `user_can_access_admin_page()`.
pub(crate) fn user_can_access_admin_page() -> Result<bool, NativeError> {
    let parent = get_admin_page_parent("")?;
    let pagenow = global("pagenow").map(|v| text_of(&v)).unwrap_or_default();
    let plugin_page = plugin_page();
    let submenu_nopriv = global_items("_wp_submenu_nopriv");
    let menu_nopriv = global_items("_wp_menu_nopriv");
    match &plugin_page {
        None if isset2(&submenu_nopriv, &parent, &pagenow) => return Ok(false),
        None => {}
        Some(page) => {
            if isset2(&submenu_nopriv, &parent, page) {
                return Ok(false);
            }
            let hookname = get_plugin_page_hookname(page, &parent)?;
            if !isset(&global_items("_registered_pages"), &hookname) {
                return Ok(false);
            }
        }
    }
    if parent.is_empty() || parent == "0" {
        // The reference's six checks here come down to: neither the file nor the plugin page is refused in
        // `$_wp_menu_nopriv` or under any parent in `$_wp_submenu_nopriv`.
        let refused = |page: &str| isset(&menu_nopriv, page) || isset_any(&submenu_nopriv, page);
        return Ok(!refused(&pagenow) && !plugin_page.as_deref().is_some_and(refused));
    }
    if plugin_page.as_deref() == Some(parent.as_str()) && isset(&menu_nopriv, &parent) {
        return Ok(false);
    }
    if let Some(Value::Array(subs)) = get(&global_items("submenu"), &key_of_str(&parent)) {
        for (_, sub) in subs {
            let slug = field(sub, 2);
            let is_plugin_page = plugin_page
                .as_deref()
                .is_some_and(|page| same_string(&slug, page));
            if is_plugin_page || same_string(&slug, &pagenow) {
                return current_user_can(&field(sub, 1));
            }
        }
    }
    for (_, item) in global_items("menu") {
        if same_string(&field(&item, 2), &parent) {
            return current_user_can(&field(&item, 1));
        }
    }
    Ok(true)
}

/// `get_admin_page_title()`; sets `$title` as it does.
fn get_admin_page_title() -> Result<String, NativeError> {
    if let Some(title) = global("title").filter(|t| !empty(t)) {
        return Ok(text_of(&title));
    }
    let found = |title: Value| -> Result<String, NativeError> {
        let _ = speedyspec_php::set_global("title", &title);
        Ok(text_of(&title))
    };
    let pagenow = global("pagenow").map(|v| text_of(&v)).unwrap_or_default();
    let typenow = global("typenow").filter(|t| !empty(t)).map(|v| text_of(&v));
    let plugin_page = plugin_page();
    let hook = {
        let name = get_plugin_page_hookname(plugin_page.as_deref().unwrap_or_default(), &pagenow)?;
        truthy(&call("has_action", &[Value::Str(name.clone())])?).then_some(name)
    };
    let parent = get_admin_page_parent("")?;
    let menu = global_items("menu");
    let is = |value: &Value, page: &Option<String>| {
        page.as_deref().is_some_and(|p| same_string(value, p))
    };
    if parent.is_empty() || parent == "0" {
        for (_, item) in &menu {
            let title = field(item, 3);
            if matches!(title, Value::Null) {
                return found(field(item, 0));
            }
            if same_string(&field(item, 2), &pagenow)
                || (is(&field(item, 2), &plugin_page) && {
                    // `$hook === $menu_array[5]`: both null is a match too.
                    let id = field(item, 5);
                    match &hook {
                        Some(hook) => same_string(&id, hook),
                        None => matches!(id, Value::Null),
                    }
                })
            {
                return found(title);
            }
        }
        return Ok(global("title").map(|t| text_of(&t)).unwrap_or_default());
    }
    let page_query = global("_GET").is_some_and(|get| isset(&items(Some(get)), "page"));
    for (parent_key, subs) in global_items("submenu") {
        // `$pagenow === $parent` and friends: an integer key never equals a string.
        let parent_name = match &parent_key {
            Key::Str(name) => Some(name.as_str()),
            Key::Int(_) => None,
        };
        for (_, sub) in items(Some(subs)) {
            let slug = field(&sub, 2);
            let under_this_parent = parent_name == Some(pagenow.as_str())
                || (parent_name.is_some() && plugin_page.as_deref() == parent_name)
                || (plugin_page.is_some() && plugin_page == hook)
                || (pagenow == "admin.php" && !same_string(&slug, &parent))
                || typenow.as_ref().is_some_and(|t| {
                    parent_name == Some(format!("{pagenow}?post_type={t}").as_str())
                });
            if is(&slug, &plugin_page) && under_this_parent {
                return found(field(&sub, 3));
            }
            if !same_string(&slug, &pagenow) || page_query {
                continue;
            }
            let title = field(&sub, 3);
            return found(if matches!(title, Value::Null) {
                field(&sub, 0)
            } else {
                title
            });
        }
    }
    if global("title").is_none_or(|t| empty(&t)) {
        for (_, item) in &menu {
            let slug = field(item, 2);
            if is(&slug, &plugin_page) && pagenow == "admin.php" && same_string(&slug, &parent) {
                return found(field(item, 3));
            }
        }
    }
    Ok(global("title").map(|t| text_of(&t)).unwrap_or_default())
}

/// A classic screen's path, split as `_wp_admin_parse_legacy_path()` splits it.
struct LegacyScreen {
    file: String,
    path: String,
    query: Vec<(String, QueryValue)>,
}

impl LegacyScreen {
    /// `isset( $query[$key] )` (a parsed query holds no nulls).
    fn has(&self, key: &str) -> bool {
        self.query.iter().any(|(k, _)| k == key)
    }
}

fn screen_file() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9_-]*\.php$").expect("a valid pattern"))
}

/// The site admin's files that never render a screen.
const NOT_SCREENS: &[&str] = &[
    "menu.php",
    "admin-ajax.php",
    "admin-footer.php",
    "admin-functions.php",
    "admin-header.php",
    "admin-post.php",
    "async-upload.php",
    "custom-background.php",
    "custom-header.php",
    "edit-form-advanced.php",
    "edit-form-blocks.php",
    "edit-form-comment.php",
    "edit-link-form.php",
    "edit-tag-form.php",
    "install-helper.php",
    "install.php",
    "link-parse-opml.php",
    "link.php",
    "load-scripts.php",
    "load-styles.php",
    "media.php",
    "menu-header.php",
    "moderation.php",
    "ms-admin.php",
    "ms-edit.php",
    "ms-options.php",
    "ms-sites.php",
    "ms-themes.php",
    "ms-upgrade-network.php",
    "ms-users.php",
    "options-head.php",
    "setup-config.php",
    "site-health-info.php",
    "update.php",
    "upgrade-functions.php",
    "upgrade.php",
    "widgets-form-blocks.php",
    "widgets-form.php",
];

/// `_wp_admin_parse_legacy_path()` for the site admin: a screen file directly in `wp-admin/`.
fn parse_legacy_path(path: &str) -> Option<LegacyScreen> {
    if path.is_empty()
        || path
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'#')
    {
        return None;
    }
    let (file, query) = path.split_once('?').unwrap_or((path, ""));
    if !screen_file().is_match(file) {
        return None;
    }
    let args = parse_query(query);
    // link.php handles link actions; with `action=edit` it is the link edit screen.
    let link_editor = file == "link.php"
        && args
            .iter()
            .any(|(k, v)| k == "action" && *v == QueryValue::Text(b"edit".to_vec()));
    if NOT_SCREENS.contains(&file) && !link_editor {
        return None;
    }
    let abspath = constant("ABSPATH")?;
    let admin_dir = std::fs::canonicalize(format!("{abspath}wp-admin/")).ok()?;
    let real_file = std::fs::canonicalize(admin_dir.join(file)).ok()?;
    // Symbolic links pointing outside the admin directory are not screens.
    if !real_file.is_file() || real_file.parent() != Some(Path::new(&admin_dir)) {
        return None;
    }
    Some(LegacyScreen {
        file: file.to_owned(),
        path: if query.is_empty() {
            file.to_owned()
        } else {
            format!("{file}?{query}")
        },
        query: args,
    })
}

/// `_wp_admin_find_menu_item()`: the first item, submenus first, whose decoded slug is one of `slugs`.
fn find_menu_item(slugs: &[String]) -> Result<Option<Value>, NativeError> {
    let submenu = global_items("submenu");
    let menu = global_items("menu");
    for slug in slugs {
        let sub_items = submenu
            .iter()
            .flat_map(|(_, subs)| items(Some(subs.clone())));
        for (_, item) in sub_items.chain(menu.iter().cloned()) {
            let candidate = field(&item, 2);
            if !matches!(candidate, Value::Null)
                && html_entity_decode(&text_of(&candidate))? == *slug
            {
                return Ok(Some(item));
            }
        }
    }
    Ok(None)
}

/// What the menu says about a screen's capability (`_wp_admin_menu_capability()`).
enum MenuCapability {
    /// The menu removed the screen: the user lacks its capability.
    Refused,
    /// The menu does not list the screen.
    Unlisted,
    Listed(Value),
}

fn menu_capability(slugs: &[String]) -> Result<MenuCapability, NativeError> {
    let menu_nopriv = global_items("_wp_menu_nopriv");
    let submenu_nopriv = global_items("_wp_submenu_nopriv");
    for slug in slugs {
        let encoded = slug.replace('&', "&amp;");
        let refused = |pages: &[(Key, Value)]| isset(pages, slug) || isset(pages, &encoded);
        if refused(&menu_nopriv)
            || submenu_nopriv
                .iter()
                .any(|(_, pages)| refused(&items(Some(pages.clone()))))
        {
            return Ok(MenuCapability::Refused);
        }
        if let Some(item) = find_menu_item(std::slice::from_ref(slug))? {
            return Ok(MenuCapability::Listed(field(&item, 1)));
        }
    }
    Ok(MenuCapability::Unlisted)
}

/// `_wp_admin_menu_title()`.
fn menu_title(slugs: &[String]) -> Result<String, NativeError> {
    let Some(item) = find_menu_item(slugs)? else {
        return Ok(String::new());
    };
    let title = field(&item, 3);
    let label = if empty(&title) {
        field(&item, 0)
    } else {
        title
    };
    Ok(parse_label(&text_of(&label)).0)
}

/// `_wp_admin_detached_site_prefix()` for the current site.
fn detached_site_prefix() -> Result<String, NativeError> {
    if !truthy(&call("is_multisite", &[])?) {
        return Ok(String::new());
    }
    let blog = php_int(&call("get_current_blog_id", &[])?);
    let network = call("get_main_network_id", &[])?;
    if php_int(&call("get_main_site_id", &[network])?) == blog {
        return Ok(String::new());
    }
    Ok(format!("/sites/{blog}"))
}

/// A classic screen served through the legacy contract.
fn legacy_page(
    path: &str,
    title: String,
    menu_current: Option<&str>,
) -> Result<Neutral, NativeError> {
    let mut fields = vec![
        ("path".to_owned(), Neutral::String(path.to_owned())),
        ("title".to_owned(), Neutral::String(title)),
        (
            "component".to_owned(),
            Neutral::String("core/legacy".into()),
        ),
    ];
    if let Some(current) = menu_current {
        fields.push((
            "menuCurrent".to_owned(),
            Neutral::String(current.to_owned()),
        ));
    }
    let src = format!("{}/wp-admin/{path}", detached_site_prefix()?);
    fields.push((
        "legacy".to_owned(),
        Neutral::map([("src".to_owned(), Neutral::String(src))]),
    ));
    Ok(Neutral::map(fields))
}

/// `$query['post_type']` when it names a registered post type, else `""`.
fn typenow_of(query: &[(String, QueryValue)]) -> Result<Value, NativeError> {
    match query_text(query, "post_type") {
        Some(post_type) if truthy(&call("post_type_exists", std::slice::from_ref(&post_type))?) => {
            Ok(post_type)
        }
        _ => Ok(Value::Str(String::new())),
    }
}

/// `$query['page']` through `plugin_basename()`, when it is a non-empty string.
fn plugin_page_of(query: &[(String, QueryValue)]) -> Result<Option<Value>, NativeError> {
    match query_text(query, "page").filter(|page| !text_of(page).is_empty()) {
        Some(page) => Ok(Some(call("plugin_basename", &[page])?)),
        None => Ok(None),
    }
}

/// `wp_admin_page_exists() && user_can_access_admin_page()` with the screen's globals set.
fn screen_access(
    file: &str,
    plugin_page: Option<Value>,
    typenow: Value,
) -> Result<bool, NativeError> {
    let _request = RequestGlobals::enter(
        Value::Str(file.to_owned()),
        plugin_page.unwrap_or(Value::Null),
        typenow,
        Value::Null,
    );
    Ok(wp_admin_page_exists()? && user_can_access_admin_page()?)
}

/// Whether `user` is the signed-in user of this request (the checks read the current user's capabilities).
fn signed_in_as(user: Option<u64>) -> Result<bool, NativeError> {
    let Some(user) = user else { return Ok(false) };
    Ok(u64::try_from(current_user_id()?).is_ok_and(|current| current == user && current > 0))
}

impl PhpClassicAdmin {
    fn user_can_access_page(
        &self,
        page: &AdminPath,
        user: Option<u64>,
    ) -> Result<bool, NativeError> {
        if !signed_in_as(user)? || !self.load() {
            return Ok(false);
        }
        let (file, query) = page.as_str().split_once('?').unwrap_or((page.as_str(), ""));
        let query = parse_query(query);
        screen_access(file, plugin_page_of(&query)?, typenow_of(&query)?)
    }

    /// `wp-admin/admin.php`'s `$page_hook` for `page` and `typenow`.
    fn plugin_page_hookname(
        &self,
        page: &str,
        typenow: &str,
    ) -> Result<Option<String>, NativeError> {
        if !self.load() {
            return Ok(None);
        }
        let plugin_page = call("plugin_basename", &[Value::Str(page.to_owned())])?;
        // As admin.php has them when it looks the hook up (get_admin_page_parent() reads them, and may set
        // $parent_file): the request's globals are put back.
        let _request = RequestGlobals::enter(
            Value::Str("admin.php".into()),
            plugin_page.clone(),
            Value::Str(typenow.to_owned()),
            Value::Null,
        );
        let the_parent = if typenow.is_empty() {
            "admin.php".to_owned()
        } else {
            format!("admin.php?post_type={typenow}")
        };
        let hook = |parent: Value| -> Result<Option<String>, NativeError> {
            let hook = get_plugin_page_hook(&[plugin_page.clone(), parent])?;
            Ok((!empty(&hook)).then(|| text_of(&hook)))
        };
        match hook(Value::Str(the_parent))? {
            Some(found) => Ok(Some(found)),
            None => hook(plugin_page.clone()),
        }
    }

    fn legacy(&self, path: &str, user: Option<u64>) -> Result<Option<Neutral>, NativeError> {
        let Some(screen) = parse_legacy_path(path) else {
            return Ok(None);
        };
        if !signed_in_as(user)? || !truthy(&call("is_user_logged_in", &[])?) || !self.load() {
            return Ok(None);
        }
        let (plugin_page, candidates) = if screen.has("page") {
            let Some(page) = plugin_page_of(&screen.query)? else {
                return Ok(None);
            };
            let candidates = vec![text_of(&page)];
            (Some(page), candidates)
        } else {
            if screen.file == "admin.php" {
                // Only the importer's screen; its redirect and refusal are the importer answer's.
                return Ok(self.importer(path)?.filter(
                    |answer| matches!(answer, Neutral::Map(m) if m.contains_key("legacy")),
                ));
            }
            let mut slugs = vec![screen.path.clone()];
            if let Some(post_type) = query_text(&screen.query, "post_type") {
                slugs.push(format!("{}?post_type={}", screen.file, text_of(&post_type)));
            }
            slugs.push(screen.file.clone());
            let capability = match menu_capability(&slugs)? {
                MenuCapability::Refused => return Ok(None),
                // `null === $capability`: an unlisted screen, or a listed one without a capability, needs `read`.
                MenuCapability::Unlisted | MenuCapability::Listed(Value::Null) => {
                    Value::Str("read".into())
                }
                MenuCapability::Listed(capability) => capability,
            };
            if !current_user_can(&capability)? {
                return Ok(None);
            }
            (None, slugs)
        };
        if !screen_access(&screen.file, plugin_page, typenow_of(&screen.query)?)? {
            return Ok(None);
        }
        Ok(Some(legacy_page(path, menu_title(&candidates)?, None)?))
    }

    fn importer(&self, path: &str) -> Result<Option<Neutral>, NativeError> {
        if !truthy(&call("is_user_logged_in", &[])?) {
            return Ok(None);
        }
        let Some(screen) = parse_legacy_path(path) else {
            return Ok(None);
        };
        let importer = query_text(&screen.query, "import");
        let (true, false, Some(importer)) =
            (screen.file == "admin.php", screen.has("page"), importer)
        else {
            return Ok(None);
        };
        if !self.load() {
            return Ok(None);
        }
        if !current_user_can(&Value::Str("import".into()))? {
            let message =
                translate("Sorry, you are not allowed to import content into this site.")?;
            return Ok(Some(Neutral::map([
                ("code".to_owned(), Neutral::String("rest_forbidden".into())),
                ("message".to_owned(), Neutral::String(message.clone())),
                (
                    "data".to_owned(),
                    Neutral::map([
                        ("status".to_owned(), Neutral::Int(403)),
                        ("markup".to_owned(), Neutral::String(message)),
                    ]),
                ),
            ])));
        }
        let registered = get(&global_items("wp_importers"), &key_of(&importer))
            .filter(|entry| !matches!(entry, Value::Null))
            .cloned();
        let valid = php_int(&call("validate_file", std::slice::from_ref(&importer))?) == 0
            && match registered {
                Some(entry) => truthy(&call("is_callable", &[field(&entry, 2)])?),
                None => false,
            };
        if !valid {
            let id = text_of(&call("rawurlencode", &[importer])?);
            return Ok(Some(Neutral::map([(
                "redirect".to_owned(),
                Neutral::String(format!("import.php?invalid={id}")),
            )])));
        }
        Ok(Some(legacy_page(
            path,
            translate("Import")?,
            Some("import.php"),
        )?))
    }
}

/// `_wp_admin_page_screen( $lookup, $context )`: the classic screen of a page as `wp-admin/admin.php` sets it for the
/// path. A plugin page's hook suffix is its page hook under the file (with the `post_type` argument), or under itself,
/// else the plugin page; any other screen's is the file. The screen id is the hook suffix without `.php` (`index` is
/// `dashboard`, `edit` is `edit-{post_type}`, `edit-tags` with a taxonomy `edit-{taxonomy}`, `term` its taxonomy's
/// terms screen), with the context's `-network` or `-user` suffix.
fn page_screen(lookup: &str, context: AdminContext) -> Result<ScreenEntry, NativeError> {
    let area = match context {
        AdminContext::Site => String::new(),
        other => format!("{}/", other.as_str()),
    };
    let lookup = if !area.is_empty() && lookup.starts_with(&area) {
        &lookup[area.len()..]
    } else {
        lookup
    };
    let (file, query_string) = lookup.split_once('?').unwrap_or((lookup, ""));
    let query = parse_query(query_string);
    let suffix = match context {
        AdminContext::Site => String::new(),
        other => format!("-{}", other.as_str()),
    };
    let post_type = match query_text(&query, "post_type") {
        Some(post_type) if truthy(&call("post_type_exists", std::slice::from_ref(&post_type))?) => {
            text_of(&post_type)
        }
        _ => String::new(),
    };
    let strings: BTreeMap<String, String> = query
        .iter()
        .filter_map(|(key, value)| value.text().map(|v| (key.clone(), text_of(&v))))
        .collect();
    let entry = |id: String, hook_suffix: String, plugin_page: Option<String>| ScreenEntry {
        screen_id: id,
        query: strings.clone(),
        pagenow: Some(file.to_owned()),
        hook_suffix: Some(hook_suffix),
        plugin_page,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    if let Some(page) = query_text(&query, "page").filter(|p| !text_of(p).is_empty()) {
        let plugin_page = text_of(&call("plugin_basename", &[page])?);
        let parent = if post_type.is_empty() {
            file.to_owned()
        } else {
            format!("{file}?post_type={post_type}")
        };
        let hook = |parent: &str| -> Result<Option<String>, NativeError> {
            let hook = get_plugin_page_hook(&[
                Value::Str(plugin_page.clone()),
                Value::Str(parent.to_owned()),
            ])?;
            Ok((!empty(&hook)).then(|| text_of(&hook)))
        };
        let page_hook = match hook(&parent)? {
            Some(hook) => Some(hook),
            None => hook(&plugin_page)?,
        };
        let hook_suffix = page_hook.unwrap_or_else(|| plugin_page.clone());
        return Ok(entry(
            format!("{hook_suffix}{suffix}"),
            hook_suffix,
            Some(plugin_page),
        ));
    }
    let mut id = file.strip_suffix(".php").unwrap_or(file).to_owned();
    let taxonomy = query_text(&query, "taxonomy");
    let taxonomy_exists = |taxonomy: &Value| -> Result<bool, NativeError> {
        Ok(truthy(&call(
            "taxonomy_exists",
            std::slice::from_ref(taxonomy),
        )?))
    };
    if id == "index" {
        id = "dashboard".into();
    } else if id == "edit" {
        // As WP_Screen::get(): `edit.php` without a post type is the Posts list.
        id = format!(
            "edit-{}",
            if post_type.is_empty() {
                "post"
            } else {
                &post_type
            }
        );
    } else if id == "edit-tags"
        && let Some(taxonomy) = taxonomy
            .as_ref()
            .filter(|t| taxonomy_exists(t).unwrap_or(false))
    {
        id = format!("edit-{}", text_of(taxonomy));
    } else if id == "term" {
        // As classic's term.php: the taxonomy's terms screen, Tags by default.
        if !query.iter().any(|(key, _)| key == "taxonomy") {
            id = "edit-post_tag".into();
        } else if let Some(taxonomy) = taxonomy
            .as_ref()
            .filter(|t| taxonomy_exists(t).unwrap_or(false))
        {
            id = format!("edit-{}", text_of(taxonomy));
        }
    }
    Ok(entry(format!("{id}{suffix}"), file.to_owned(), None))
}

impl PhpClassicAdmin {
    /// `_wp_admin_page_screen()`, over the request's classic menu (built first, so plugin pages are registered); the
    /// bare file's screen (logged) when a WordPress call failed.
    pub(crate) fn page_screen(&self, lookup: &str, context: AdminContext) -> ScreenEntry {
        self.load();
        or_log(
            page_screen(lookup, context),
            "a page's classic screen",
            Self::bare_screen(lookup),
        )
    }

    /// The screen of `lookup`'s file alone: its id the file without `.php`, no query.
    pub(crate) fn bare_screen(lookup: &str) -> ScreenEntry {
        let file = lookup.split('?').next().unwrap_or(lookup).to_owned();
        ScreenEntry {
            screen_id: file.trim_end_matches(".php").to_owned(),
            query: BTreeMap::new(),
            pagenow: Some(file.clone()),
            hook_suffix: Some(file),
            plugin_page: None,
            title: None,
            parent_file: None,
            submenu_file: None,
            typenow: None,
            page_hook: None,
        }
    }

    /// `_wp_admin_menu_refuses_screen( $lookup, $context )`: with the classic menu loaded and the screen's globals
    /// set, `! user_can_access_admin_page()`. False for a path that is no classic screen, a context other than the
    /// request's (an API request is the site admin's), or a signed-out user.
    pub(crate) fn menu_refuses_screen(&self, lookup: &str, context: AdminContext) -> bool {
        let refuses = || -> Result<bool, NativeError> {
            if context != AdminContext::Site || !truthy(&call("is_user_logged_in", &[])?) {
                return Ok(false);
            }
            let Some(screen) = parse_legacy_path(lookup) else {
                return Ok(false);
            };
            if !self.load() {
                return Ok(false);
            }
            let _request = RequestGlobals::enter(
                Value::Str(screen.file.clone()),
                plugin_page_of(&screen.query)?.unwrap_or(Value::Null),
                typenow_of(&screen.query)?,
                Value::Null,
            );
            Ok(!user_can_access_admin_page()?)
        };
        or_log(refuses(), "the classic menu's refusal", false)
    }
}

impl ClassicAdmin for PhpClassicAdmin {
    fn plugin_page_hook(&self, page: &str, typenow: &str) -> Option<String> {
        or_log(
            self.plugin_page_hookname(page, typenow),
            "a plugin page's hook",
            None,
        )
    }

    fn user_can_access(&self, page: &AdminPath, user: Option<u64>) -> bool {
        or_log(
            self.user_can_access_page(page, user),
            "the admin page access check",
            false,
        )
    }

    fn page_title(&self) -> String {
        or_log(
            get_admin_page_title(),
            "get_admin_page_title()",
            String::new(),
        )
    }

    fn page_parent(&self) -> Option<String> {
        let parent = or_log(
            get_admin_page_parent(""),
            "get_admin_page_parent()",
            String::new(),
        );
        (!parent.is_empty()).then_some(parent)
    }

    /// `wp_admin_resolve_legacy_page()` for the site admin: `{path, title, component: "core/legacy", legacy: {src}}`,
    /// or `None`. An importer path resolves only to its screen (see [`ClassicAdmin::importer_screen`]).
    fn resolve_legacy(&self, path: &str, user: Option<u64>) -> Option<Neutral> {
        or_log(
            self.legacy(path, user),
            "a classic screen's resolution",
            None,
        )
    }

    /// `_wp_admin_importer_screen()`: the importer's classic screen (as [`ClassicAdmin::resolve_legacy`] answers,
    /// with `menuCurrent: "import.php"`); `{redirect: "import.php?invalid=<id>"}` for an invalid importer (the
    /// reference's `WP_Admin_Page_Redirect`); `{code: "rest_forbidden", message, data: {status: 403, markup}}` for a
    /// user without `import` (its `WP_Error`); `None` when the path is no importer screen or no user is signed in.
    fn importer_screen(&self, path: &str) -> Option<Neutral> {
        or_log(self.importer(path), "an importer screen's resolution", None)
    }
}
