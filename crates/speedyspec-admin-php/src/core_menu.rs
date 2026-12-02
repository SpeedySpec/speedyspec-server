//! `wp-admin/menu.php` for SpeedySpec: the core screens are registered pages (component `core/…`), so they take the
//! place `wp-admin/menu.php` at the reference pin gives core's items in `$menu` and `$submenu` (the same keys,
//! capabilities, classes, icons and submenu order), before `_admin_menu`, together with that file's globals. The
//! menu's hooks, `uksort()` and `menu_order` then treat them as WordPress treats core's items. Every other registered
//! page is merged by the router (`MenuBuilder::with_pages`, `merge_pages_into_menu()`).

use speedyspec_admin::is_core_page;
use speedyspec_admin_contracts::{AdminPage, PageRegistry};
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::php_array::{field, get, global_items, key_of_str, list, position_key, push, set};
use crate::wp::{call, current_user_can, function_exists, same_string, text_of, translate};

/// A top-level item of `wp-admin/menu.php`: its key, path, capability (`None`: the registered page's, where
/// menu.php works it out per request), classes, id and icon.
struct Top {
    key: i64,
    path: &'static str,
    capability: Option<&'static str>,
    classes: &'static str,
    id: &'static str,
    icon: &'static str,
    /// The item's own first submenu entry: key, label, gettext context.
    own: Option<(i64, &'static str, Option<&'static str>)>,
}

const fn top(
    key: i64,
    path: &'static str,
    capability: Option<&'static str>,
    classes: &'static str,
    id: &'static str,
    icon: &'static str,
    own: Option<(i64, &'static str, Option<&'static str>)>,
) -> Top {
    Top {
        key,
        path,
        capability,
        classes,
        id,
        icon,
        own,
    }
}

/// `wp-admin/menu.php`'s top-level items (`$menu[$key]`), for the site admin.
const TOP: &[Top] = &[
    top(
        2,
        "index.php",
        Some("read"),
        "menu-top menu-top-first menu-icon-dashboard",
        "menu-dashboard",
        "dashicons-dashboard",
        Some((0, "Home", None)),
    ),
    top(
        5,
        "edit.php",
        None,
        "menu-top menu-icon-post open-if-no-js",
        "menu-posts",
        "dashicons-admin-post",
        Some((5, "All Posts", None)),
    ),
    top(
        10,
        "upload.php",
        Some("upload_files"),
        "menu-top menu-icon-media",
        "menu-media",
        "dashicons-admin-media",
        Some((5, "Library", Some("media library menu item"))),
    ),
    top(
        15,
        "link-manager.php",
        Some("manage_links"),
        "menu-top menu-icon-links",
        "menu-links",
        "dashicons-admin-links",
        Some((5, "All Links", Some("admin menu"))),
    ),
    top(
        20,
        "edit.php?post_type=page",
        None,
        "menu-top menu-icon-page",
        "menu-pages",
        "dashicons-admin-page",
        Some((5, "All Pages", None)),
    ),
    top(
        25,
        "edit-comments.php",
        Some("edit_posts"),
        "menu-top menu-icon-comments",
        "menu-comments",
        "dashicons-admin-comments",
        Some((0, "All Comments", None)),
    ),
    top(
        60,
        "themes.php",
        None,
        "menu-top menu-icon-appearance",
        "menu-appearance",
        "dashicons-admin-appearance",
        Some((5, "Themes", None)),
    ),
    top(
        65,
        "plugins.php",
        Some("activate_plugins"),
        "menu-top menu-icon-plugins",
        "menu-plugins",
        "dashicons-admin-plugins",
        Some((5, "Installed Plugins", None)),
    ),
    top(
        75,
        "tools.php",
        Some("edit_posts"),
        "menu-top menu-icon-tools",
        "menu-tools",
        "dashicons-admin-tools",
        Some((5, "Available Tools", None)),
    ),
    top(
        80,
        "options-general.php",
        Some("manage_options"),
        "menu-top menu-icon-settings",
        "menu-settings",
        "dashicons-admin-settings",
        Some((10, "General", Some("settings screen"))),
    ),
];

/// Users at 70 for a user who may list users, Profile there for anyone else (menu.php:316-332).
const USERS: Top = top(
    70,
    "users.php",
    Some("list_users"),
    "menu-top menu-icon-users",
    "menu-users",
    "dashicons-admin-users",
    Some((5, "All Users", None)),
);
const PROFILE: Top = top(
    70,
    "profile.php",
    Some("read"),
    "menu-top menu-icon-users",
    "menu-users",
    "dashicons-admin-users",
    Some((5, "Profile", None)),
);

/// `wp-admin/menu.php`'s separators.
const SEPARATORS: &[(i64, &str)] = &[
    (4, "separator1"),
    (59, "separator2"),
    (99, "separator-last"),
];

/// `wp-admin/menu.php`'s other submenu items: parent, key, path, capability (`None`: the registered page's).
const SUB: &[(&str, i64, &str, Option<&str>)] = &[
    ("index.php", 5, "my-sites.php", Some("read")),
    ("index.php", 10, "update-core.php", None),
    ("upload.php", 10, "media-new.php", Some("upload_files")),
    ("link-manager.php", 10, "link-add.php", Some("manage_links")),
    (
        "link-manager.php",
        15,
        "edit-tags.php?taxonomy=link_category",
        Some("manage_categories"),
    ),
    ("edit.php", 10, "post-new.php", None),
    (
        "edit.php?post_type=page",
        10,
        "post-new.php?post_type=page",
        None,
    ),
    ("themes.php", 6, "theme-install.php", Some("install_themes")),
    (
        "themes.php",
        7,
        "site-editor.php",
        Some("edit_theme_options"),
    ),
    (
        "themes.php",
        7,
        "site-editor.php?p=/pattern",
        Some("edit_theme_options"),
    ),
    ("themes.php", 8, "customize.php", Some("customize")),
    (
        "themes.php",
        10,
        "font-library.php",
        Some("edit_theme_options"),
    ),
    (
        "themes.php",
        11,
        "nav-menus.php",
        Some("edit_theme_options"),
    ),
    (
        "plugins.php",
        10,
        "plugin-install.php",
        Some("install_plugins"),
    ),
    ("plugins.php", 15, "plugin-editor.php", Some("edit_plugins")),
    ("users.php", 10, "user-new.php", None),
    ("users.php", 15, "profile.php", Some("read")),
    ("profile.php", 10, "user-new.php", None),
    ("tools.php", 10, "import.php", Some("import")),
    ("tools.php", 15, "export.php", Some("export")),
    (
        "tools.php",
        20,
        "site-health.php",
        Some("view_site_health_checks"),
    ),
    (
        "tools.php",
        25,
        "export-personal-data.php",
        Some("export_others_personal_data"),
    ),
    (
        "tools.php",
        30,
        "erase-personal-data.php",
        Some("erase_others_personal_data"),
    ),
    ("tools.php", 35, "ms-delete-site.php", Some("delete_site")),
    ("tools.php", 50, "network.php", Some("setup_network")),
    (
        "options-general.php",
        12,
        "options-connectors.php",
        Some("manage_options"),
    ),
    (
        "options-general.php",
        15,
        "options-writing.php",
        Some("manage_options"),
    ),
    (
        "options-general.php",
        20,
        "options-reading.php",
        Some("manage_options"),
    ),
    (
        "options-general.php",
        25,
        "options-discussion.php",
        Some("manage_options"),
    ),
    (
        "options-general.php",
        30,
        "options-media.php",
        Some("manage_options"),
    ),
    (
        "options-general.php",
        40,
        "options-permalink.php",
        Some("manage_options"),
    ),
    (
        "options-general.php",
        45,
        "options-privacy.php",
        Some("manage_privacy_options"),
    ),
];

fn s(text: &str) -> Value {
    Value::Str(text.to_owned())
}

/// A registered page's capability, its `capability_callback` applied.
fn page_capability(page: &AdminPage) -> String {
    match &page.capability_filter {
        Some(filter) => filter.capability(&page.capability),
        None => page.capability.clone(),
    }
}

/// `__( $text )`, or `_x( $text, $context )`.
fn label(text: &str, context: Option<&str>) -> Result<String, NativeError> {
    match context {
        Some(context) if function_exists("_x") => Ok(text_of(&call("_x", &[s(text), s(context)])?)),
        _ => translate(text),
    }
}

/// `wp-admin/menu.php`'s globals: `$compat`, the back-compat parents (the users/profile pair by `list_users`, as
/// menu.php:316 and :326 set it), and the last object and utility menu keys.
fn globals(list_users: bool) {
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
    let compat = compat.iter().map(|(k, v)| (key_of_str(k), s(v))).collect();
    let _ = speedyspec_php::set_global("compat", &Value::Array(compat));
    let users = if list_users {
        ("profile.php", "users.php")
    } else {
        ("users.php", "profile.php")
    };
    let parents = [
        users,
        ("post.php", "edit.php"),
        ("post-new.php", "edit.php"),
        ("edit-pages.php", "edit.php?post_type=page"),
        ("page-new.php", "edit.php?post_type=page"),
        ("wpmu-admin.php", "tools.php"),
        ("ms-admin.php", "tools.php"),
    ];
    crate::php_array::with_global("_wp_real_parent_file", |real| {
        for (file, parent) in parents {
            set(real, key_of_str(file), s(parent));
        }
    });
    let _ = speedyspec_php::set_global("_wp_last_object_menu", &Value::Int(25));
    let _ = speedyspec_php::set_global("_wp_last_utility_menu", &Value::Int(80));
}

/// `$submenu[$parent][$key] = $item`, or appended when `key` is `None` or taken.
fn add_sub(submenu: &mut Vec<(Key, Value)>, parent: &str, key: Option<i64>, item: Value) {
    let mut subs = crate::php_array::items(get(submenu, &key_of_str(parent)).cloned());
    match key {
        Some(key) if get(&subs, &Key::Int(key)).is_none() => set(&mut subs, Key::Int(key), item),
        _ => push(&mut subs, item),
    }
    crate::php_array::ksort(&mut subs);
    set(submenu, key_of_str(parent), Value::Array(subs));
}

/// Runs `wp-admin/menu.php`'s part: its globals, then the core registered pages in core's places.
pub(crate) fn add_core_pages(pages: &dyn PageRegistry) -> Result<(), NativeError> {
    let list_users = current_user_can(&s("list_users"))?;
    globals(list_users);
    let core: Vec<AdminPage> = pages
        .pages()
        .into_iter()
        .filter(|page| page.menu.is_some() && is_core_page(page))
        .collect();
    if core.is_empty() {
        return Ok(());
    }
    let mut menu = global_items("menu");
    let mut submenu = global_items("submenu");
    let tops: Vec<&Top> = TOP
        .iter()
        .chain([if list_users { &USERS } else { &PROFILE }])
        .collect();
    // menu.php's separators, as it always adds them.
    for (key, slug) in SEPARATORS {
        set(
            &mut menu,
            Key::Int(*key),
            list(vec![
                s(""),
                s("read"),
                s(slug),
                s(""),
                s("wp-menu-separator"),
            ]),
        );
    }
    let mut placed: Vec<String> = Vec::new();
    // Top level first, as menu.php adds a screen's item before its submenu.
    for page in &core {
        let menu_args = page.menu.as_ref().expect("filtered");
        let path = page.path.as_str();
        let capability =
            |table: Option<&str>| table.map_or_else(|| page_capability(page), str::to_owned);
        if let Some(entry) = tops.iter().find(|t| t.path == path) {
            let item = list(vec![
                s(menu_args.label.as_deref().unwrap_or(&page.title)),
                s(&capability(entry.capability)),
                s(path),
                s(""),
                s(entry.classes),
                s(entry.id),
                s(menu_args.icon.as_deref().unwrap_or(entry.icon)),
            ]);
            set(&mut menu, Key::Int(entry.key), item);
            if let Some((key, text, context)) = entry.own {
                let own = list(vec![
                    s(&label(text, context)?),
                    s(&capability(entry.capability)),
                    s(path),
                ]);
                add_sub(&mut submenu, path, Some(key), own);
            }
            placed.push(path.to_owned());
        } else if menu_args.parent.is_none() && !SUB.iter().any(|(_, _, sub, _)| *sub == path) {
            // A core screen menu.php does not list: at its position, as menu.php places a post type's menu.
            let item = list(vec![
                s(menu_args.label.as_deref().unwrap_or(&page.title)),
                s(&page_capability(page)),
                s(path),
                s(""),
                s("menu-top"),
                s(""),
                s(menu_args.icon.as_deref().unwrap_or("")),
            ]);
            match menu_args
                .position
                .filter(|p| p.fract() == 0.0)
                .map(position_key)
            {
                Some(key) if get(&menu, &key).is_none() => set(&mut menu, key, item),
                _ => push(&mut menu, item),
            }
            placed.push(path.to_owned());
        }
    }
    for page in &core {
        let path = page.path.as_str();
        if placed.iter().any(|p| p == path) {
            continue;
        }
        let menu_args = page.menu.as_ref().expect("filtered");
        let (parent, key, capability) = match SUB
            .iter()
            .find(|(parent, _, sub, _)| *sub == path && placed.iter().any(|p| p == parent))
        {
            Some((parent, key, _, capability)) => (
                (*parent).to_owned(),
                Some(*key),
                capability.map_or_else(|| page_capability(page), str::to_owned),
            ),
            None => match &menu_args.parent {
                Some(parent) => (parent.as_str().to_owned(), None, page_capability(page)),
                None => continue,
            },
        };
        // A self-entry menu.php added already names this page.
        let duplicate = crate::php_array::items(get(&submenu, &key_of_str(&parent)).cloned())
            .iter()
            .any(|(_, item)| same_string(&field(item, 2), path));
        if duplicate {
            continue;
        }
        let item = list(vec![
            s(menu_args.label.as_deref().unwrap_or(&page.title)),
            s(&capability),
            s(path),
        ]);
        add_sub(&mut submenu, &parent, key, item);
    }
    let _ = speedyspec_php::set_global("menu", &Value::Array(menu));
    let _ = speedyspec_php::set_global("submenu", &Value::Array(submenu));
    Ok(())
}
