//! The menu builder: entries from every source, merged by path, pruned by capability, sorted by position.

use std::rc::Rc;

use speedyspec_admin_contracts::{AdminError, MenuEntry, MenuSource, MenuTree, PageRegistry};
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
                Some(parent) => parent.children.push(child),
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

/// Builds the admin menu from its sources, in order: a later source's entry replaces an earlier one at the same path
/// (its children merged the same way), so registered pages placed after the classic menu win.
pub struct MenuBuilder {
    sources: Vec<Rc<dyn MenuSource>>,
    identity: Rc<dyn Identity>,
}

/// `incoming` merged into `level`: the same path replaces the fields that are set (the capability only with a label),
/// children merge recursively.
fn merge(level: &mut Vec<MenuEntry>, incoming: Vec<MenuEntry>) {
    for entry in incoming {
        match level.iter_mut().find(|e| e.path == entry.path) {
            Some(existing) => {
                // An unlabeled entry is a parent stub: it carries children, and owns no other field.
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

/// Positioned entries by position, then the rest in order (a stable sort keeps insertion order for ties).
fn sort(level: &mut [MenuEntry]) {
    level.sort_by(|a, b| match (a.position, b.position) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => std::cmp::Ordering::Equal,
    });
}

impl MenuBuilder {
    pub fn new(sources: Vec<Rc<dyn MenuSource>>, identity: Rc<dyn Identity>) -> Self {
        MenuBuilder { sources, identity }
    }

    /// The menu `user` sees.
    pub fn build(&self, user: Option<u64>) -> Result<MenuTree, AdminError> {
        let mut top: Vec<MenuEntry> = Vec::new();
        for source in &self.sources {
            merge(&mut top, source.entries(user)?);
        }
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
            let mut children: Vec<MenuEntry> = entry
                .children
                .drain(..)
                .filter(|child| self.can(user, &child.capability))
                .map(|mut child| {
                    child.children = self.prune(std::mem::take(&mut child.children), user);
                    child
                })
                .collect();
            sort(&mut children);
            entry.children = children;
            if self.can(user, &entry.capability) {
                out.push(entry);
            } else if let Some(first) = entry.children.first() {
                entry.path = first.path.clone();
                entry.capability = first.capability.clone();
                out.push(entry);
            }
        }
        sort(&mut out);
        out
    }
}
