//! The menu builder, as the detached admin's router builds the menu it serves: the menu tree of its sources
//! (`wp_admin_get_menu_tree()`, in the order WordPress built `$menu`), then the registered pages merged in as
//! `merge_pages_into_menu()` merges them. Nothing is sorted afterwards.

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, AdminPage, AdminPath, MenuEntry, MenuPlacement, MenuSource, MenuTree, PageRegistry,
};
use speedyspec_operation_contracts::Identity;

/// Builds the admin menu.
///
/// 1. The tree: every source's entries, merged by path (a later source's entry takes the fields it sets, children
///    merged the same way), in their order, pruned by capability. An unlabeled entry is a parent stub (submenu items
///    whose parent is not in the menu); stubs wait for step 3.
/// 2. The registered pages with a menu placement other than the core screens ([`is_core_page`]: the classic menu
///    places those), in registry order, as `merge_pages_into_menu()` merges them: a page
///    the user may not open is skipped; a page already in the tree (top level, or a child) takes the page's label and
///    icon and keeps its place; a page whose parent is a top-level entry is spliced in among its children at its
///    position (as an index), else appended; any other page is a top-level entry, placed before the first entry added
///    here with a greater position, else appended. Only integer positions count.
/// 3. Each stub's children go under the top-level entry at the stub's path, after its own; a stub with no such
///    entry is not shown (WordPress never shows a submenu whose parent is not in the menu).
pub struct MenuBuilder {
    sources: Vec<Rc<dyn MenuSource>>,
    pages: Option<Rc<dyn PageRegistry>>,
    identity: Rc<dyn Identity>,
}

/// `incoming` merged into `level` by path: the same path takes the fields that are set (the capability only with a
/// label), children merge recursively; a new path is appended.
fn merge(level: &mut Vec<MenuEntry>, incoming: Vec<MenuEntry>) {
    for entry in incoming {
        match level.iter_mut().find(|e| e.path == entry.path) {
            Some(existing) => {
                if !entry.label.is_empty() {
                    existing.label = entry.label;
                    existing.capability = entry.capability;
                }
                if entry.icon.is_some() {
                    existing.icon = entry.icon;
                }
                if entry.count.is_some() {
                    existing.count = entry.count;
                }
                if entry.position.is_some() {
                    existing.position = entry.position;
                }
                merge(&mut existing.children, entry.children);
            }
            None => level.push(entry),
        }
    }
}

/// Whether `page` is one of SpeedySpec's core screens (component `core/…`, as `register_admin_page()` reads the
/// prefix): they stand in for `wp-admin/menu.php`'s items, so the classic menu places them in `$menu` and the
/// builder does not merge them again.
pub fn is_core_page(page: &AdminPage) -> bool {
    page.component.as_str().starts_with("core/")
}

/// A registered page's capability, its `capability_callback` applied (`_wp_admin_page_capability()`).
fn page_capability(page: &AdminPage) -> String {
    match &page.capability_filter {
        Some(filter) => filter.capability(&page.capability),
        None => page.capability.clone(),
    }
}

/// `override_menu_item()`: the page's label and icon on the entry already in the tree.
fn override_entry(entry: &mut MenuEntry, menu: &MenuPlacement) {
    if let Some(label) = &menu.label {
        entry.label = label.clone();
    }
    if menu.icon.is_some() {
        entry.icon = menu.icon.clone();
    }
}

/// `merge_pages_into_menu()`: `pages` (each with the capability the user was checked for) into `tree`.
fn merge_pages(tree: &mut Vec<MenuEntry>, pages: Vec<(AdminPage, String)>) {
    let mut positions: Vec<(AdminPath, f64)> = Vec::new();
    for (page, capability) in pages {
        let Some(menu) = &page.menu else { continue };
        // `is_int( $menu['position'] )`: a fraction is no position.
        let position = menu.position.filter(|p| p.is_finite() && p.fract() == 0.0);
        let item = MenuEntry {
            path: page.path.clone(),
            label: menu.label.clone().unwrap_or_else(|| page.title.clone()),
            icon: menu.icon.clone(),
            count: None,
            capability,
            position,
            children: Vec::new(),
        };

        // Replace the label and icon of an item that is already in the menu.
        let mut existing = false;
        for top in tree.iter_mut() {
            if top.path == page.path {
                override_entry(top, menu);
                existing = true;
                break;
            }
            if let Some(child) = top.children.iter_mut().find(|c| c.path == page.path) {
                override_entry(child, menu);
                existing = true;
                break;
            }
        }
        if existing {
            continue;
        }

        if let Some(parent) = &menu.parent
            && let Some(top) = tree.iter_mut().find(|e| &e.path == parent)
        {
            let count = top.children.len();
            let offset = position.map_or(count, |p| (p.max(0.0) as usize).min(count));
            top.children.insert(offset, item);
            continue;
        }

        // Top level: before the first added item with a greater position, otherwise at the end.
        let mut offset = tree.len();
        if let Some(position) = position {
            if let Some(i) = tree.iter().position(|e| {
                positions
                    .iter()
                    .any(|(path, at)| *path == e.path && *at > position)
            }) {
                offset = i;
            }
            positions.push((page.path.clone(), position));
        }
        tree.insert(offset, item);
    }
}

impl MenuBuilder {
    /// A builder over `sources` (the classic menu, or any other tree), without registered pages.
    pub fn new(sources: Vec<Rc<dyn MenuSource>>, identity: Rc<dyn Identity>) -> Self {
        MenuBuilder {
            sources,
            pages: None,
            identity,
        }
    }

    /// The same, with `pages` merged into the tree.
    pub fn with_pages(mut self, pages: Rc<dyn PageRegistry>) -> Self {
        self.pages = Some(pages);
        self
    }

    /// The menu `user` sees.
    pub fn build(&self, user: Option<u64>) -> Result<MenuTree, AdminError> {
        let mut tree: Vec<MenuEntry> = Vec::new();
        let mut stubs: Vec<MenuEntry> = Vec::new();
        for source in &self.sources {
            let (labeled, unlabeled): (Vec<_>, Vec<_>) = source
                .entries(user)?
                .into_iter()
                .partition(|e| !e.label.is_empty());
            merge(&mut tree, labeled);
            merge(&mut stubs, unlabeled);
        }
        let mut tree = self.prune(tree, user);
        if let Some(pages) = &self.pages {
            let visible = pages
                .pages()
                .into_iter()
                .filter(|page| page.menu.is_some() && !is_core_page(page))
                .map(|page| {
                    let capability = page_capability(&page);
                    (page, capability)
                })
                .filter(|(_, capability)| self.can(user, capability))
                .collect();
            merge_pages(&mut tree, visible);
        }
        for stub in stubs {
            let Some(top) = tree.iter_mut().find(|e| e.path == stub.path) else {
                continue;
            };
            for child in stub.children {
                if self.can(user, &child.capability)
                    && !top.children.iter().any(|c| c.path == child.path)
                {
                    top.children.push(child);
                }
            }
        }
        Ok(MenuTree(tree))
    }

    fn can(&self, user: Option<u64>, capability: &str) -> bool {
        user.is_some() && self.identity.can(user, capability, &[])
    }

    /// Entries `user` may see. A top-level entry the user may not open but with visible children stays, pointing at
    /// its first visible child, as WordPress's menu does.
    fn prune(&self, level: Vec<MenuEntry>, user: Option<u64>) -> Vec<MenuEntry> {
        let mut out = Vec::new();
        for mut entry in level {
            let children: Vec<MenuEntry> = entry
                .children
                .drain(..)
                .filter(|child| self.can(user, &child.capability))
                .map(|mut child| {
                    child.children = self.prune(std::mem::take(&mut child.children), user);
                    child
                })
                .collect();
            entry.children = children;
            if self.can(user, &entry.capability) {
                out.push(entry);
            } else if let Some(first) = entry.children.first() {
                entry.path = first.path.clone();
                entry.capability = first.capability.clone();
                out.push(entry);
            }
        }
        out
    }
}
