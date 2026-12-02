//! `wp-admin/menu.php` for SpeedySpec, ported to Rust: core's file never runs. Its sequence ([`reference`]) runs
//! here before `_admin_menu`, and the core screens (registered pages whose component is `core/…`) take the places
//! it gives core's items in `$menu` and `$submenu`: the same keys, capabilities, classes, icons and submenu order,
//! with the labels, count bubbles and capabilities it works out per request. The post type loop and the attachment
//! taxonomies ([`post_types`]) add their items as menu.php does, a core screen at the same path or not. The menu's
//! hooks, `uksort()` and `menu_order` then treat them as WordPress treats core's items. Every other registered page
//! is merged by the router (`MenuBuilder::with_pages`, `merge_pages_into_menu()`).
//!
//! Patterns: Template Method ([`reference::run`] is menu.php's fixed sequence; [`Placer`] decides how each item
//! lands), Lazy Load ([`reference::Facts`] asks WordPress for update counts and the theme only when an item needs
//! them).

mod appearance;
mod post_types;
mod reference;

use speedyspec_admin::is_core_page;
use speedyspec_admin_contracts::{AdminPage, PageRegistry};
use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::php_array::{
    field, get, global_items, key_of, key_of_str, list, position_key, push, set,
};
use crate::wp::{current_user_can, php_bytes, same_string};

/// Every path `wp-admin/menu.php` may link to (`_add_themes_utility_last()`'s theme-editor.php too). A core screen
/// at one of these paths shows only where menu.php puts it this request; on a request where menu.php leaves its item
/// out (multisite, the theme, the user), the screen has no menu item either.
const REFERENCE_SCREENS: &[&str] = &[
    "index.php",
    "my-sites.php",
    "update-core.php",
    "upload.php",
    "media-new.php",
    "link-manager.php",
    "link-add.php",
    "edit-tags.php?taxonomy=link_category",
    "edit-comments.php",
    "edit.php",
    "post-new.php",
    "edit.php?post_type=page",
    "post-new.php?post_type=page",
    "themes.php",
    "theme-install.php",
    "site-editor.php",
    "site-editor.php?p=/pattern",
    "font-library.php",
    "customize.php",
    "nav-menus.php",
    "theme-editor.php",
    "plugins.php",
    "plugin-install.php",
    "plugin-editor.php",
    "users.php",
    "user-new.php",
    "profile.php",
    "tools.php",
    "import.php",
    "export.php",
    "site-health.php",
    "export-personal-data.php",
    "erase-personal-data.php",
    "ms-delete-site.php",
    "network.php",
    "options-general.php",
    "options-connectors.php",
    "options-writing.php",
    "options-reading.php",
    "options-discussion.php",
    "options-media.php",
    "options-permalink.php",
    "options-privacy.php",
];

/// When one of menu.php's items appears.
#[derive(Clone, Copy)]
pub(super) enum Gate<'a> {
    /// When this core screen, or a core page at the item's own path, is registered.
    Screen(&'a str),
    /// Always, as menu.php adds it: the post type loop's items, whose screens serve any post type or taxonomy.
    Classic,
}

/// Whose label an item shows when a core page is registered at its path.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Label {
    /// The registered page's (menu label, else title); menu.php's when none is registered.
    Page,
    /// menu.php's, always: it carries a count bubble, or menu.php picks it per request (Editor, Design, Patterns).
    Reference,
}

/// `$menu` and `$submenu` as menu.php fills them, and the core pages it has placed.
pub(super) struct Placer {
    core: Vec<AdminPage>,
    menu: Vec<(Key, Value)>,
    submenu: Vec<(Key, Value)>,
    placed: Vec<String>,
}

impl Placer {
    fn page(&self, path: &[u8]) -> Option<&AdminPage> {
        self.core
            .iter()
            .find(|page| page.path.as_str().as_bytes() == path)
    }

    /// Whether a core page is registered at `screen` (to skip working out a label no item shows).
    pub(super) fn registered(&self, screen: &str) -> bool {
        self.page(screen.as_bytes()).is_some()
    }

    fn mark(&mut self, path: &str) {
        if !self.placed.iter().any(|p| p == path) {
            self.placed.push(path.to_owned());
        }
    }

    /// Whether the item is shown, marking the core screen it stands for as placed.
    fn open(&mut self, gate: Gate, path: &[u8]) -> bool {
        let screen = match gate {
            Gate::Classic => return true,
            Gate::Screen(screen) => screen,
        };
        let registered = self.page(screen.as_bytes()).is_some();
        if registered {
            self.mark(screen);
        }
        registered || self.page(path).is_some()
    }

    /// The registered page at `path`, marked as placed: its label and its icon.
    fn take(&mut self, path: &[u8]) -> Option<(String, Option<String>)> {
        let page = self.page(path)?;
        let menu = page.menu.as_ref()?;
        let found = (
            menu.label.clone().unwrap_or_else(|| page.title.clone()),
            menu.icon.clone(),
        );
        let path = page.path.as_str().to_owned();
        self.mark(&path);
        Some(found)
    }

    /// `isset( $menu[ $key ] )`.
    pub(super) fn isset(&self, key: i64) -> bool {
        get(&self.menu, &Key::Int(key)).is_some_and(|v| !matches!(v, Value::Null))
    }

    /// `$menu[ $key ] = $fields` (label, capability, path, page title, classes, id, icon).
    pub(super) fn top(&mut self, gate: Gate, key: i64, mut fields: Vec<Value>, label: Label) {
        let path = php_bytes(&fields[2]);
        if !self.open(gate, &path) {
            return;
        }
        if let Some((page_label, icon)) = self.take(&path) {
            if label == Label::Page {
                fields[0] = Value::Str(page_label);
            }
            if let Some(icon) = icon {
                fields[6] = Value::Str(icon);
            }
        }
        set(&mut self.menu, Key::Int(key), list(fields));
    }

    /// A separator: `$menu[ $key ] = array( '', 'read', $slug, '', 'wp-menu-separator' )`.
    pub(super) fn separator(&mut self, key: i64, slug: &str) {
        let fields = ["", "read", slug, "", "wp-menu-separator"];
        let fields = fields.iter().map(|f| Value::Str((*f).to_owned())).collect();
        set(&mut self.menu, Key::Int(key), list(fields));
    }

    /// `$submenu[ $parent ][ $key ] = $fields` (label, capability, path, and menu.php's page title and classes when
    /// it gives them). A registered page's label stands in, except on the parent's own entry.
    pub(super) fn sub(
        &mut self,
        gate: Gate,
        parent: &Value,
        key: i64,
        mut fields: Vec<Value>,
        label: Label,
    ) {
        let path = php_bytes(&fields[2]);
        if !self.open(gate, &path) {
            return;
        }
        if let Some((page_label, _)) = self.take(&path)
            && label == Label::Page
            && path != php_bytes(parent)
        {
            fields[0] = Value::Str(page_label);
        }
        let parent = key_of(parent);
        let mut subs = crate::php_array::items(get(&self.submenu, &parent).cloned());
        set(&mut subs, Key::Int(key), list(fields));
        set(&mut self.submenu, parent, Value::Array(subs));
    }

    /// The core pages menu.php does not list: a top-level page at its integer position's key (as menu.php places a
    /// post type's menu), or appended; a child appended under its registered parent.
    fn place_unlisted(&mut self) {
        let unlisted: Vec<AdminPage> = self
            .core
            .iter()
            .filter(|page| {
                let path = page.path.as_str();
                !self.placed.iter().any(|p| p == path) && !REFERENCE_SCREENS.contains(&path)
            })
            .cloned()
            .collect();
        let s = |text: &str| Value::Str(text.to_owned());
        for page in &unlisted {
            let menu = page.menu.as_ref().expect("core pages have menu arguments");
            let label = s(menu.label.as_deref().unwrap_or(&page.title));
            let path = s(page.path.as_str());
            let capability = s(&page_capability(page));
            let Some(parent) = &menu.parent else {
                let icon = s(menu.icon.as_deref().unwrap_or(""));
                let item = list(vec![
                    label,
                    capability,
                    path,
                    s(""),
                    s("menu-top"),
                    s(""),
                    icon,
                ]);
                match menu.position.filter(|p| p.fract() == 0.0).map(position_key) {
                    Some(key) if get(&self.menu, &key).is_none() => set(&mut self.menu, key, item),
                    _ => push(&mut self.menu, item),
                }
                continue;
            };
            let parent = key_of_str(parent.as_str());
            let mut subs = crate::php_array::items(get(&self.submenu, &parent).cloned());
            // An entry menu.php added already names this page.
            if subs
                .iter()
                .any(|(_, item)| same_string(&field(item, 2), page.path.as_str()))
            {
                continue;
            }
            push(&mut subs, list(vec![label, capability, path]));
            set(&mut self.submenu, parent, Value::Array(subs));
        }
    }
}

/// A registered page's capability, its `capability_callback` applied.
fn page_capability(page: &AdminPage) -> String {
    match &page.capability_filter {
        Some(filter) => filter.capability(&page.capability),
        None => page.capability.clone(),
    }
}

/// `wp-admin/menu.php`'s globals: `$compat`, the back-compat parents (the users/profile pair by `list_users`, as
/// menu.php:316 and :326 set it), and the last object and utility menu keys.
fn globals(list_users: bool, last_object_menu: i64) {
    let s = |text: &str| Value::Str(text.to_owned());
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
    let _ = speedyspec_php::set_global("_wp_last_object_menu", &Value::Int(last_object_menu));
    let _ = speedyspec_php::set_global("_wp_last_utility_menu", &Value::Int(80));
}

/// Runs `wp-admin/menu.php`'s part: its globals and, when SpeedySpec's core screens are registered, its sequence.
pub(crate) fn add_core_pages(pages: &dyn PageRegistry) -> Result<(), NativeError> {
    let list_users = current_user_can(&Value::Str("list_users".into()))?;
    let core: Vec<AdminPage> = pages
        .pages()
        .into_iter()
        .filter(|page| page.menu.is_some() && is_core_page(page))
        .collect();
    if core.is_empty() {
        globals(list_users, 25);
        return Ok(());
    }
    let mut placer = Placer {
        core,
        menu: global_items("menu"),
        submenu: global_items("submenu"),
        placed: Vec::new(),
    };
    let last_object_menu = reference::run(&mut placer, list_users)?;
    placer.place_unlisted();
    globals(list_users, last_object_menu);
    let _ = speedyspec_php::set_global("menu", &Value::Array(placer.menu));
    let _ = speedyspec_php::set_global("submenu", &Value::Array(placer.submenu));
    Ok(())
}
