//! The menu builder: entries from every source, merged by path as the detached admin's router merges registered pages
//! into `wp_admin_get_menu_tree()` (`merge_pages_into_menu()`), then pruned by capability. The order is never sorted
//! again: the classic menu comes in the order WordPress built it (`strnatcasecmp`, `menu_order`).

use std::rc::Rc;

use speedyspec_admin_contracts::{
    AdminError, AdminPath, MenuEntry, MenuSource, MenuTree, PageRegistry,
};
use speedyspec_operation_contracts::Identity;

/// Registered pages that have a menu placement, as menu entries: top-level pages first, then each child under its
/// parent. A child whose parent is not a registered page becomes a parent stub, so another source's entry for that
/// path merges with it.
pub struct PagesMenuSource {
    pages: Rc<dyn PageRegistry>,
}

impl PagesMenuSource {
    pub fn new(pages: Rc<dyn PageRegistry>) -> Self {
        PagesMenuSource { pages }
    }
}

impl MenuSource for PagesMenuSource {
    fn entries(&self, _user: Option<u64>) -> Result<Vec<MenuEntry>, AdminError> {
        let pages = self.pages.pages();
        let mut top: Vec<MenuEntry> = Vec::new();
        let mut children: Vec<(MenuEntry, &speedyspec_admin_contracts::AdminPath)> = Vec::new();
        for page in &pages {
            let Some(menu) = &page.menu else { continue };
            let entry = MenuEntry {
                path: page.path.clone(),
                label: menu.label.clone(),
                icon: menu.icon.clone(),
                count: None,
                capability: page.capability.clone(),
                position: menu.position,
                children: Vec::new(),
            };
            match &menu.parent {
                None => top.push(entry),
                Some(parent) => children.push((entry, parent)),
            }
        }
        for (child, parent) in children {
            match top.iter_mut().find(|e| &e.path == parent) {
                // At its position as an index among its siblings, as the router splices it in.
                Some(parent) => {
                    let count = parent.children.len();
                    let offset = child
                        .position
                        .filter(|p| p.is_finite())
                        .map_or(count, |p| (p.max(0.0) as usize).min(count));
                    parent.children.insert(offset, child);
                }
                None => top.push(MenuEntry {
                    path: parent.clone(),
                    label: String::new(),
                    icon: None,
                    count: None,
                    capability: child.capability.clone(),
                    position: None,
                    children: vec![child],
                }),
            }
        }
        Ok(top)
    }
}

/// Builds the admin menu from its sources, in order, each merged into the tree as the router's
/// `merge_pages_into_menu()` merges registered pages: an entry already in the tree (top level or child) keeps its place
/// and takes the incoming label, capability, icon and count; a new top-level entry goes before the first entry added
/// with a greater position, else at the end; a new child goes at its position as an index among its siblings, else
/// at the end. An unlabeled entry is a parent stub: its children merge under that path.
pub struct MenuBuilder {
    sources: Vec<Rc<dyn MenuSource>>,
    identity: Rc<dyn Identity>,
}

/// The tree being merged, with the positions of the top-level entries added with one.
struct Merge {
    top: Vec<MenuEntry>,
    positions: Vec<(AdminPath, f64)>,
}

/// The incoming fields an entry already in the tree takes (an unlabeled stub owns none but its children).
fn take_fields(existing: &mut MenuEntry, entry: &MenuEntry) {
    if !entry.label.is_empty() {
        existing.label = entry.label.clone();
        existing.capability = entry.capability.clone();
    }
    if entry.icon.is_some() {
        existing.icon = entry.icon.clone();
    }
    if entry.count.is_some() {
        existing.count = entry.count;
    }
}

impl Merge {
    /// The entry at `path` anywhere in the tree.
    fn find(&mut self, path: &AdminPath) -> Option<&mut MenuEntry> {
        if let Some(i) = self.top.iter().position(|e| &e.path == path) {
            return Some(&mut self.top[i]);
        }
        self.top
            .iter_mut()
            .flat_map(|e| e.children.iter_mut())
            .find(|c| &c.path == path)
    }

    /// `children` under `parent`, a top-level entry of the tree.
    fn add_children(&mut self, parent: &AdminPath, children: Vec<MenuEntry>) {
        for child in children {
            if let Some(existing) = self.find(&child.path) {
                take_fields(existing, &child);
                continue;
            }
            let Some(parent) = self.top.iter_mut().find(|e| &e.path == parent) else {
                continue;
            };
            let count = parent.children.len();
            let offset = child
                .position
                .filter(|p| p.is_finite())
                .map_or(count, |p| (p.max(0.0) as usize).min(count));
            parent.children.insert(offset, child);
        }
    }

    fn add(&mut self, mut entry: MenuEntry) {
        if let Some(existing) = self.find(&entry.path) {
            take_fields(existing, &entry);
            let path = entry.path.clone();
            self.add_children(&path, std::mem::take(&mut entry.children));
            return;
        }
        let mut offset = self.top.len();
        if let Some(position) = entry.position {
            let after = |e: &MenuEntry| {
                self.positions
                    .iter()
                    .any(|(p, at)| *p == e.path && *at > position)
            };
            if let Some(i) = self.top.iter().position(after) {
                offset = i;
            }
            self.positions.push((entry.path.clone(), position));
        }
        self.top.insert(offset, entry);
    }
}

impl MenuBuilder {
    pub fn new(sources: Vec<Rc<dyn MenuSource>>, identity: Rc<dyn Identity>) -> Self {
        MenuBuilder { sources, identity }
    }

    /// The menu `user` sees.
    pub fn build(&self, user: Option<u64>) -> Result<MenuTree, AdminError> {
        let mut merge = Merge {
            top: Vec::new(),
            positions: Vec::new(),
        };
        for source in &self.sources {
            for entry in source.entries(user)? {
                merge.add(entry);
            }
        }
        let mut top = merge.top;
        // A parent stub no source labeled has no menu item: WordPress never shows a submenu whose parent is not in
        // the menu.
        top.retain(|entry| !entry.label.is_empty());
        Ok(MenuTree(self.prune(top, user)))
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
