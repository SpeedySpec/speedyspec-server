//! The classic menu: built as the detached admin's `wp_admin_load_classic_menu()` builds it (the steps of
//! `wp-includes/admin/menu.php` around `_admin_menu` and `admin_menu`), and read as `wp_admin_get_menu_tree()` reads
//! it, as a menu source.
//!
//! Patterns: Memento ([`RequestGlobals`] keeps the request's screen globals while the menu is built, and puts them
//! back); Adapter ([`ClassicMenuSource`], `$menu`/`$submenu` as menu entries).

use std::cell::Cell;
use std::cmp::Ordering;
use std::rc::Rc;
use std::sync::OnceLock;

use regex::Regex;
use speedyspec_admin_contracts::{
    AdminError, AdminPage, AdminPath, MenuEntry, MenuSource, PageRegistry,
};
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::classic_admin::{user_can_access_admin_page, wp_admin_page_exists};
use crate::menu_functions::get_plugin_page_hookname;
use crate::php_array::{
    self, compare_keys, field, get, global_items, items, key_of, key_of_str, key_text, list,
    position_key, push, set,
};
use crate::wp::{
    apply_filters, call, constant, current_user_can, did_action, do_action, empty, error_log,
    function_exists, html_entity_decode, is_string, parse_query, query_text, same_string, text_of,
    truthy,
};

fn failed(err: impl std::fmt::Debug) -> AdminError {
    AdminError::Handler {
        code: "admin_menu_failed".into(),
        message: format!("{err:?}"),
        status: 500,
    }
}

fn field_text(item: &[(Key, Value)], i: i64) -> String {
    get(item, &Key::Int(i)).map(text_of).unwrap_or_default()
}

fn set_global_items(name: &str, value: Vec<(Key, Value)>) {
    // Writing a global only fails with no request open; the menu is built inside one.
    let _ = speedyspec_php::set_global(name, &Value::Array(value));
}

/// `isset( $array[$key] )`.
fn isset(items: &[(Key, Value)], key: &Key) -> bool {
    get(items, key).is_some_and(|v| !matches!(v, Value::Null))
}

/// The screen globals of the request (`$pagenow`, `$plugin_page`, `$typenow`, `$parent_file`), kept while something
/// else is set in their place, and put back when dropped (a global that was not set comes back as `null`).
pub(crate) struct RequestGlobals(Vec<(&'static str, Value)>);

impl RequestGlobals {
    const NAMES: [&'static str; 4] = ["pagenow", "plugin_page", "typenow", "parent_file"];

    /// Keeps the globals; changes nothing.
    pub(crate) fn keep() -> Self {
        RequestGlobals(
            Self::NAMES
                .iter()
                .map(|name| (*name, speedyspec_php::global(name).unwrap_or(Value::Null)))
                .collect(),
        )
    }

    /// Keeps the globals, then sets them to these values.
    pub(crate) fn enter(
        pagenow: Value,
        plugin_page: Value,
        typenow: Value,
        parent_file: Value,
    ) -> Self {
        let kept = Self::keep();
        for (name, value) in Self::NAMES
            .iter()
            .zip([pagenow, plugin_page, typenow, parent_file])
        {
            let _ = speedyspec_php::set_global(name, &value);
        }
        kept
    }
}

impl Drop for RequestGlobals {
    fn drop(&mut self) {
        for (name, value) in &self.0 {
            let _ = speedyspec_php::set_global(name, value);
        }
    }
}

/// The classic menu of the request, built once (`wp_admin_load_classic_menu()` for the site admin).
#[derive(Clone)]
pub(crate) struct ClassicMenu {
    built: Rc<Cell<bool>>,
    pages: Rc<dyn PageRegistry>,
}

impl ClassicMenu {
    pub(crate) fn new(built: Rc<Cell<bool>>, pages: Rc<dyn PageRegistry>) -> Self {
        ClassicMenu { built, pages }
    }

    /// Builds the menu, unless it was built in this request: by this area, or by whatever fired `admin_menu` first
    /// (the menu is then used as it is). Then fires `admin_init`, once per request, when the user may use the admin
    /// (the dashboard's access check passes), as `wp_admin_load_classic_menu()` does: importers register there.
    pub(crate) fn load(&self) -> Result<(), AdminError> {
        if self.built.replace(true) || did_action("admin_menu").map_err(failed)? {
            return Ok(());
        }
        let can_access = {
            // As the dashboard, which every admin user may see, so the menu's hooks see no other screen.
            let _request = RequestGlobals::enter(
                Value::Str("index.php".into()),
                Value::Null,
                Value::Str(String::new()),
                Value::Null,
            );
            build(self.pages.as_ref()).map_err(failed)?;
            // wp-includes/admin/menu.php's access check, which ends the menu file with wp_die() when it fails.
            wp_admin_page_exists().map_err(failed)?
                && user_can_access_admin_page().map_err(failed)?
        };
        if can_access && !did_action("admin_init").map_err(failed)? {
            do_action("admin_init", &[]).map_err(failed)?;
        }
        Ok(())
    }
}

/// `wp-admin/menu.php`'s back-compat globals: `$compat` (the hook names of old top-level files) and the old
/// top-level files' parents.
fn core_menu_globals() {
    if speedyspec_php::global("compat").is_none() {
        let compat = [
            ("index", "dashboard"),
            ("edit", "posts"),
            ("post", "posts"),
            ("upload", "media"),
            ("link-manager", "links"),
            ("edit-pages", "pages"),
            ("page", "pages"),
            ("edit-comments", "comments"),
            ("options-general", "settings"),
            ("themes", "appearance"),
        ];
        set_global_items(
            "compat",
            compat
                .iter()
                .map(|(k, v)| (key_of_str(k), Value::Str((*v).into())))
                .collect(),
        );
    }
    let parents = [
        ("post.php", "edit.php"),
        ("post-new.php", "edit.php"),
        ("edit-pages.php", "edit.php?post_type=page"),
        ("page-new.php", "edit.php?post_type=page"),
        ("wpmu-admin.php", "tools.php"),
        ("ms-admin.php", "tools.php"),
    ];
    php_array::with_global("_wp_real_parent_file", |real| {
        for (file, parent) in parents {
            if get(real, &key_of_str(file)).is_none() {
                set(real, key_of_str(file), Value::Str(parent.into()));
            }
        }
    });
}

/// A registered page's capability, its `capability_callback` applied.
fn page_capability(page: &AdminPage) -> String {
    match &page.capability_filter {
        Some(filter) => filter.capability(&page.capability),
        None => page.capability.clone(),
    }
}

/// Whether `$menu` has an item for `path` (its slug, or a plugin page slug served as `admin.php?page=<slug>`).
fn in_menu(menu: &[(Key, Value)], path: &str) -> bool {
    let plugin_slug = path.strip_prefix("admin.php?page=");
    menu.iter().any(|(_, item)| {
        let slug = field(item, 2);
        same_string(&slug, path) || plugin_slug.is_some_and(|p| same_string(&slug, p))
    })
}

/// The registered pages with a menu placement, put in `$menu` and `$submenu` where `wp-admin/menu.php` puts core's
/// items (SpeedySpec's core screens are registered pages, and the core menu file never runs): a top-level page at
/// its position's key (or appended), a child under its parent at its position as an index (or appended). So the
/// menu's hooks, `uksort()` and `menu_order` see them as WordPress's see core's. A page already in the menu, or
/// whose parent is not, is left to the router's merge.
fn add_registered_pages(pages: &dyn PageRegistry) {
    let mut menu = global_items("menu");
    let mut submenu = global_items("submenu");
    let registered = pages.pages();
    for page in &registered {
        let Some(placement) = page.menu.as_ref().filter(|m| m.parent.is_none()) else {
            continue;
        };
        let path = page.path.as_str();
        if in_menu(&menu, path) {
            continue;
        }
        let item = list(vec![
            Value::Str(placement.label.clone()),
            Value::Str(page_capability(page)),
            Value::Str(path.to_owned()),
            Value::Str(page.title.clone()),
            Value::Str("menu-top".into()),
            Value::Str(String::new()),
            Value::Str(placement.icon.clone().unwrap_or_default()),
        ]);
        match placement
            .position
            .filter(|p| p.is_finite())
            .map(position_key)
        {
            Some(key) if get(&menu, &key).is_none() => set(&mut menu, key, item),
            _ => push(&mut menu, item),
        }
    }
    for page in &registered {
        let Some((placement, parent)) = page
            .menu
            .as_ref()
            .and_then(|m| m.parent.as_ref().map(|p| (m, p.as_str())))
        else {
            continue;
        };
        if !in_menu(&menu, parent) {
            continue;
        }
        let mut subs: Vec<Value> = items(get(&submenu, &key_of_str(parent)).cloned())
            .into_iter()
            .map(|(_, v)| v)
            .collect();
        if subs
            .iter()
            .any(|sub| same_string(&field(sub, 2), page.path.as_str()))
        {
            continue;
        }
        let item = list(vec![
            Value::Str(placement.label.clone()),
            Value::Str(page_capability(page)),
            Value::Str(page.path.as_str().to_owned()),
            Value::Str(page.title.clone()),
        ]);
        let offset = placement
            .position
            .filter(|p| p.is_finite())
            .map_or(subs.len(), |p| (p.max(0.0) as usize).min(subs.len()));
        subs.insert(offset, item);
        set(&mut submenu, key_of_str(parent), list(subs));
    }
    set_global_items("menu", menu);
    set_global_items("submenu", submenu);
}

/// `wp-admin/menu.php` (the registered pages in core's place, and its globals), then `wp-includes/admin/menu.php`
/// for the site admin, up to (not including) its access check.
fn build(pages: &dyn PageRegistry) -> Result<(), NativeError> {
    core_menu_globals();
    add_registered_pages(pages);
    do_action("_admin_menu", &[])?;
    admin_page_hooks()?;
    prune_submenus()?;
    reparent();
    do_action("admin_menu", &[Value::Str(String::new())])?;
    prune_menu()?;
    natcase_sort_menu();
    custom_menu_order()?;
    drop_separators();
    if function_exists("add_menu_classes") {
        let menu = call("add_menu_classes", &[Value::Array(global_items("menu"))])?;
        set_global_items("menu", items(Some(menu)));
    }
    Ok(())
}

/// `basename( $path, '.php' )`.
fn basename_php(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    let base = trimmed.rsplit('/').next().unwrap_or_default();
    match base.strip_suffix(".php") {
        Some(stem) if !stem.is_empty() => stem.to_owned(),
        _ => base.to_owned(),
    }
}

/// The hook names of the top-level pages (`$admin_page_hooks`), `$compat` applied.
fn admin_page_hooks() -> Result<(), NativeError> {
    let compat = global_items("compat");
    for (_, item) in global_items("menu") {
        let slug_value = field(&item, 2);
        let slug = text_of(&slug_value);
        let name = match slug.split_once('?') {
            Some((file, args)) => {
                let args = parse_query(args);
                match query_text(&args, "post_type") {
                    Some(post_type) => text_of(&post_type),
                    None => basename_php(file),
                }
            }
            None => basename_php(&slug),
        };
        let name = call("sanitize_title", &[Value::Str(name)])?;
        let name = match get(&compat, &key_of(&name)).filter(|v| !matches!(v, Value::Null)) {
            Some(compat) => compat.clone(),
            None if empty(&name) => continue,
            None => name,
        };
        php_array::with_global("admin_page_hooks", |hooks| {
            set(hooks, key_of(&slug_value), name)
        });
    }
    Ok(())
}

/// Removes the submenu items the user may not use, listing them in `$_wp_submenu_nopriv`.
fn prune_submenus() -> Result<(), NativeError> {
    let mut nopriv: Vec<(Key, Value)> = Vec::new();
    let mut submenu = Vec::new();
    for (parent, subs) in global_items("submenu") {
        let mut kept = Vec::new();
        for (index, data) in items(Some(subs)) {
            if current_user_can(&field(&data, 1))? {
                kept.push((index, data));
            } else {
                let mut pages = items(get(&nopriv, &parent).cloned());
                set(&mut pages, key_of(&field(&data, 2)), Value::Bool(true));
                set(&mut nopriv, parent.clone(), Value::Array(pages));
            }
        }
        if !kept.is_empty() {
            submenu.push((parent, Value::Array(kept)));
        }
    }
    set_global_items("submenu", submenu);
    set_global_items("_wp_submenu_nopriv", nopriv);
    set_global_items("_wp_menu_nopriv", Vec::new());
    Ok(())
}

/// A top-level item whose first submenu item is another page links to that page instead.
fn reparent() {
    let mut menu = global_items("menu");
    let mut submenu = global_items("submenu");
    let mut real = global_items("_wp_real_parent_file");
    let mut nopriv = global_items("_wp_submenu_nopriv");
    for (_, item) in menu.iter_mut() {
        let old = field(item, 2);
        let old_key = key_of(&old);
        let subs = match get(&submenu, &old_key) {
            Some(Value::Array(subs)) if !subs.is_empty() => subs.clone(),
            _ => continue,
        };
        let new = field(&subs[0].1, 2);
        if new == old {
            continue;
        }
        set(&mut real, old_key.clone(), new.clone());
        if let Value::Array(fields) = item {
            set(fields, Key::Int(2), new.clone());
        }
        let new_key = key_of(&new);
        let mut moved = items(get(&submenu, &new_key).cloned());
        for (index, entry) in subs {
            set(&mut moved, index, entry);
        }
        php_array::remove(&mut submenu, &old_key);
        set(&mut submenu, new_key.clone(), Value::Array(moved));
        if let Some(pages) = get(&nopriv, &old_key).cloned() {
            set(&mut nopriv, new_key, pages);
        }
    }
    set_global_items("menu", menu);
    set_global_items("submenu", submenu);
    set_global_items("_wp_real_parent_file", real);
    set_global_items("_wp_submenu_nopriv", nopriv);
}

/// Marks the top-level items the user may not use in `$_wp_menu_nopriv`, drops a lone submenu item that is its
/// parent, and drops an item left with no submenu and no access.
fn prune_menu() -> Result<(), NativeError> {
    let mut submenu = global_items("submenu");
    let mut nopriv = global_items("_wp_menu_nopriv");
    let mut menu = Vec::new();
    for (id, data) in global_items("menu") {
        let slug = field(&data, 2);
        let key = key_of(&slug);
        if !current_user_can(&field(&data, 1))? {
            set(&mut nopriv, key.clone(), Value::Bool(true));
        }
        if let Some(Value::Array(subs)) = get(&submenu, &key)
            && subs.len() == 1
            && field(&subs[0].1, 2) == slug
        {
            php_array::remove(&mut submenu, &key);
        }
        let no_submenu = get(&submenu, &key).is_none_or(empty);
        if no_submenu && isset(&nopriv, &key) {
            continue;
        }
        menu.push((id, data));
    }
    set_global_items("menu", menu);
    set_global_items("submenu", submenu);
    set_global_items("_wp_menu_nopriv", nopriv);
    Ok(())
}

/// `strnatcasecmp( $a, $b )`.
fn strnatcasecmp(a: &str, b: &str) -> Ordering {
    let order = call(
        "strnatcasecmp",
        &[Value::Str(a.to_owned()), Value::Str(b.to_owned())],
    )
    .map_or_else(
        |error| {
            error_log(&format!(
                "SpeedySpec admin: strnatcasecmp() failed: {error:?}"
            ));
            0
        },
        |v| crate::wp::php_int(&v),
    );
    order.cmp(&0)
}

/// `uksort( $menu, 'strnatcasecmp' )`.
fn natcase_sort_menu() {
    let mut menu = global_items("menu");
    menu.sort_by(|(a, _), (b, _)| strnatcasecmp(&key_text(a), &key_text(b)));
    set_global_items("menu", menu);
}

/// `array_flip()` of a list of slugs: each string or integer value to its key.
fn flip(list: &Value) -> Vec<(Key, Value)> {
    let mut out = Vec::new();
    for (key, value) in items(Some(list.clone())) {
        if matches!(value, Value::Int(_)) || is_string(&value) {
            let index = match key {
                Key::Int(i) => Value::Int(i),
                Key::Str(s) => Value::Str(s),
            };
            set(&mut out, key_of(&value), index);
        }
    }
    out
}

/// `$a <=> $b` for the positions `array_flip()` gives (integers or strings).
fn spaceship(a: Option<&Value>, b: Option<&Value>) -> Ordering {
    match (a, b) {
        (Some(a), Some(b)) => compare_keys(&key_of(a), &key_of(b)),
        (Some(_), None) => Ordering::Greater,
        (None, Some(_)) => Ordering::Less,
        (None, None) => Ordering::Equal,
    }
}

/// The `custom_menu_order` and `menu_order` filters, with `sort_menu()`'s order.
fn custom_menu_order() -> Result<(), NativeError> {
    if !truthy(&apply_filters("custom_menu_order", Value::Bool(false))?) {
        return Ok(());
    }
    let menu = global_items("menu");
    let order = php_array::list(menu.iter().map(|(_, item)| field(item, 2)).collect());
    let filtered = apply_filters("menu_order", order.clone())?;
    let (menu_order, default_order) = (flip(&filtered), flip(&order));
    set_global_items("menu_order", menu_order.clone());
    set_global_items("default_menu_order", default_order.clone());
    let position = |order: &[(Key, Value)], item: &Value| {
        get(order, &key_of(&field(item, 2)))
            .filter(|v| !matches!(v, Value::Null))
            .cloned()
    };
    let mut values: Vec<Value> = menu.into_iter().map(|(_, item)| item).collect();
    values.sort_by(
        |a, b| match (position(&menu_order, a), position(&menu_order, b)) {
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (Some(x), Some(y)) => spaceship(Some(&x), Some(&y)),
            (None, None) => spaceship(
                position(&default_order, a).as_ref(),
                position(&default_order, b).as_ref(),
            ),
        },
    );
    set_global_items("menu", items(Some(php_array::list(values))));
    Ok(())
}

/// Drops a separator after another, and a separator at the end.
fn drop_separators() {
    let mut previous_was_separator = false;
    let mut menu: Vec<(Key, Value)> = global_items("menu")
        .into_iter()
        .filter(|(_, data)| {
            let separator = text_of(&field(data, 4))
                .to_ascii_lowercase()
                .contains("wp-menu-separator");
            let keep = !(separator && previous_was_separator);
            previous_was_separator = separator;
            keep
        })
        .collect();
    if menu
        .last()
        .is_some_and(|(_, data)| same_string(&field(data, 4), "wp-menu-separator"))
    {
        menu.pop();
    }
    set_global_items("menu", menu);
}

/// `$menu` and `$submenu` as menu entries, the menu built first ([`ClassicMenu::load`]).
pub struct ClassicMenuSource {
    menu: ClassicMenu,
}

impl ClassicMenuSource {
    pub(crate) fn new(menu: ClassicMenu) -> Self {
        ClassicMenuSource { menu }
    }
}

fn file_exists(path: &str) -> bool {
    call("file_exists", &[Value::Str(path.into())]).is_ok_and(|v| truthy(&v))
}

fn is_dir(path: &str) -> bool {
    call("is_dir", &[Value::Str(path.into())]).is_ok_and(|v| truthy(&v))
}

/// `_wp_admin_menu_slug_is_plugin_page()`.
fn is_plugin_page(slug: &str, parent: &str) -> Result<bool, AdminError> {
    let hook = get_plugin_page_hookname(slug, parent).map_err(failed)?;
    if call("has_action", &[Value::Str(hook)]).is_ok_and(|v| truthy(&v)) {
        return Ok(true);
    }
    let file = slug.split('?').next().unwrap_or_default();
    let (Some(plugins), Some(abspath)) = (constant("WP_PLUGIN_DIR"), constant("ABSPATH")) else {
        return Ok(false);
    };
    Ok(slug != "index.php"
        && file_exists(&format!("{plugins}/{file}"))
        && !file_exists(&format!("{abspath}wp-admin/{file}")))
}

/// `_wp_admin_menu_sub_item_path()` for the site admin.
fn sub_item_path(slug: &str, parent: &str, admin_is_parent: bool) -> Result<String, AdminError> {
    if !is_plugin_page(slug, parent)? {
        return Ok(slug.to_owned());
    }
    let parent_file = parent.split('?').next().unwrap_or_default();
    let under_parent = match (constant("WP_PLUGIN_DIR"), constant("ABSPATH")) {
        (Some(plugins), Some(abspath)) => {
            (!admin_is_parent
                && file_exists(&format!("{plugins}/{parent_file}"))
                && !is_dir(&format!("{plugins}/{parent}")))
                || file_exists(&format!("{abspath}wp-admin/{parent_file}"))
        }
        _ => false,
    };
    let base = if under_parent { parent } else { "admin.php" };
    let query = Value::Array(vec![(Key::Str("page".into()), Value::Str(slug.to_owned()))]);
    call("add_query_arg", &[query, Value::Str(base.to_owned())])
        .map(|v| text_of(&v))
        .map_err(failed)
}

fn span_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<span\b[^>]*\bclass\s*=\s*(["'])(.*?)["'][^>]*>"#)
            .expect("a valid pattern")
    })
}

fn tag_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<(/?)span\b[^>]*>").expect("a valid pattern"))
}

/// `_wp_admin_span_element_length()`: the length of the `<span>` element starting at `offset`, nested spans included.
fn span_length(html: &str, offset: usize) -> usize {
    let mut depth = 0i32;
    for tag in tag_regex().captures_iter(&html[offset..]) {
        depth += if tag[1].is_empty() { 1 } else { -1 };
        if depth == 0 {
            let whole = tag.get(0).expect("the match");
            return whole.end();
        }
    }
    html.len() - offset
}

/// `_wp_admin_parse_menu_label()`: the plain-text label and the bubble's count.
pub(crate) fn parse_label(label: &str) -> (String, Option<u32>) {
    let mut label = label.to_owned();
    let mut count = None;
    let found = span_regex().captures_iter(&label).find_map(|span| {
        let classes: Vec<&str> = span
            .get(2)
            .map_or("", |m| m.as_str())
            .split_whitespace()
            .collect();
        let bubble = classes
            .iter()
            .any(|c| matches!(*c, "awaiting-mod" | "update-plugins" | "menu-counter"));
        let number = classes.iter().find_map(|c| {
            c.strip_prefix("count-")
                .filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
        });
        (bubble || number.is_some()).then(|| {
            (
                span.get(0).expect("the match").start(),
                number.map(str::to_owned),
            )
        })
    });
    if let Some((offset, number)) = found {
        let length = span_length(&label, offset);
        let bubble = label[offset..offset + length].to_owned();
        count = match number {
            Some(n) => n.parse().ok(),
            None => {
                let text = Regex::new(r"<[^>]*>")
                    .expect("a valid pattern")
                    .replace_all(&bubble, " ")
                    .into_owned();
                Regex::new(r"\d[\d.,\u{a0}\u{202f}]*")
                    .expect("a valid pattern")
                    .find(&text)
                    .and_then(|m| {
                        m.as_str()
                            .chars()
                            .filter(char::is_ascii_digit)
                            .collect::<String>()
                            .parse()
                            .ok()
                    })
            }
        };
        label = format!("{} {}", &label[..offset], &label[offset + length..]);
    }
    let stripped =
        call("wp_strip_all_tags", &[Value::Str(label.clone())]).map_or(label, |v| text_of(&v));
    let decoded = call(
        "html_entity_decode",
        &[
            Value::Str(stripped.clone()),
            Value::Int(3 | 48),
            Value::Str("UTF-8".into()),
        ],
    )
    .map_or(stripped, |v| text_of(&v));
    (
        decoded.split_whitespace().collect::<Vec<_>>().join(" "),
        count,
    )
}

/// `_wp_admin_menu_tree_item()`'s path: entities decoded, and the Customizer's `return` argument dropped (outside
/// `wp-admin/*.php` it would return to the router's REST URL).
fn tree_path(path: &str) -> Result<String, AdminError> {
    let path = html_entity_decode(path).map_err(failed)?;
    let file = path
        .trim_start_matches('?')
        .split('?')
        .next()
        .unwrap_or_default();
    if file == "customize.php" && path.contains("return=") {
        return call(
            "remove_query_arg",
            &[Value::Str("return".into()), Value::Str(path.clone())],
        )
        .map(|v| text_of(&v))
        .map_err(failed);
    }
    Ok(path)
}

/// A menu entry; a path the admin cannot name (`AdminPath` refuses it) is logged and left out.
fn entry(
    path: &str,
    label: &str,
    icon: &str,
    capability: &str,
    position: Option<f64>,
    children: Vec<MenuEntry>,
) -> Result<Option<MenuEntry>, AdminError> {
    let path = tree_path(path)?;
    let Ok(admin_path) = AdminPath::new(&path) else {
        error_log(&format!(
            "SpeedySpec admin: the classic menu item {label:?} has the path {path:?}, which the admin cannot serve; it is left out of the menu."
        ));
        return Ok(None);
    };
    let (label, count) = parse_label(label);
    Ok(Some(MenuEntry {
        path: admin_path,
        label,
        icon: (!icon.is_empty()).then(|| icon.to_owned()),
        count,
        capability: capability.to_owned(),
        position,
        children,
    }))
}

impl MenuSource for ClassicMenuSource {
    fn entries(&self, _user: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        self.menu.load()?;
        let menu = global_items("menu");
        let submenu = global_items("submenu");
        let mut out = Vec::new();
        let mut listed: Vec<String> = Vec::new();
        for (_, item) in menu {
            let Value::Array(item) = item else { continue };
            let slug_value = get(&item, &Key::Int(2)).cloned().unwrap_or(Value::Null);
            if !is_string(&slug_value) || empty(&slug_value) {
                continue;
            }
            let slug = text_of(&slug_value);
            if field_text(&item, 4).contains("wp-menu-separator") {
                continue;
            }
            listed.push(slug.clone());
            let subs = sub_items(get(&submenu, &key_of_str(&slug)));
            let (path, admin_is_parent, capability) = match subs.first() {
                Some(first) => {
                    let first_slug = field_text(first, 2);
                    let admin = is_plugin_page(&first_slug, &slug)?;
                    let path = if admin {
                        format!("admin.php?page={first_slug}")
                    } else {
                        first_slug
                    };
                    (path, admin, field_text(first, 1))
                }
                None if current_user_can(get(&item, &Key::Int(1)).unwrap_or(&Value::Null))
                    .map_err(failed)? =>
                {
                    let admin = is_plugin_page(&slug, "admin.php")?;
                    let path = if admin {
                        format!("admin.php?page={slug}")
                    } else {
                        slug.clone()
                    };
                    (path, admin, field_text(&item, 1))
                }
                // The classic menu shows no link either.
                None => continue,
            };
            let children = children(&subs, &slug, admin_is_parent)?;
            out.extend(entry(
                &path,
                &field_text(&item, 0),
                &field_text(&item, 6),
                &capability,
                // The tree carries no position: its order is the menu's (`uksort()`, `menu_order`).
                None,
                children,
            )?);
        }
        // Submenus whose parent is not in $menu (core's wp-admin/menu.php never runs, so options-general.php,
        // themes.php and tools.php are only $submenu keys): an unlabeled parent stub, so the builder merges the
        // items under the registered page at that path, or drops them when there is none, as WordPress does. They
        // come in strnatcasecmp order of their parents, as the menu's own items do.
        let mut orphans: Vec<&(Key, Value)> = submenu
            .iter()
            .filter(|(key, _)| {
                let parent = key_text(key);
                !parent.is_empty() && !listed.contains(&parent)
            })
            .collect();
        orphans.sort_by(|(a, _), (b, _)| strnatcasecmp(&key_text(a), &key_text(b)));
        for (key, subs) in orphans {
            let parent = key_text(key);
            let subs = sub_items(Some(subs));
            let Some(first) = subs.first() else { continue };
            let Ok(path) = AdminPath::new(&tree_path(&parent)?) else {
                continue;
            };
            out.push(MenuEntry {
                path,
                label: String::new(),
                icon: None,
                count: None,
                capability: field_text(first, 1),
                position: None,
                children: children(&subs, &parent, false)?,
            });
        }
        Ok(out)
    }
}

/// The items of one `$submenu[$parent]`.
fn sub_items(subs: Option<&Value>) -> Vec<Vec<(Key, Value)>> {
    match subs {
        Some(Value::Array(subs)) => subs
            .iter()
            .filter_map(|(_, s)| match s {
                Value::Array(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// The menu entries of `parent`'s submenu items the user may use.
fn children(
    subs: &[Vec<(Key, Value)>],
    parent: &str,
    admin_is_parent: bool,
) -> Result<Vec<MenuEntry>, AdminError> {
    let mut children = Vec::new();
    for sub in subs {
        if !current_user_can(get(sub, &Key::Int(1)).unwrap_or(&Value::Null)).map_err(failed)? {
            continue;
        }
        let child_path = sub_item_path(&field_text(sub, 2), parent, admin_is_parent)?;
        children.extend(entry(
            &child_path,
            &field_text(sub, 0),
            "",
            &field_text(sub, 1),
            None,
            Vec::new(),
        )?);
    }
    Ok(children)
}
