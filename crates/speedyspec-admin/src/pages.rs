//! The in-memory page registry.

use std::cell::RefCell;
use std::collections::HashMap;

use speedyspec_admin_contracts::{
    AdminContext, AdminError, AdminPage, AdminPath, ComponentReplacement, HelpTab, PageRegistry,
    SlotModule,
};

#[derive(Default)]
struct State {
    pages: Vec<AdminPage>,
    unregistered: std::collections::HashSet<AdminPath>,
    help: HashMap<AdminPath, Vec<HelpTab>>,
    sidebars: HashMap<(AdminPath, AdminContext), String>,
    replacements: Vec<ComponentReplacement>,
    slots: Vec<SlotModule>,
}

/// Pages, help, replacements and slot modules for one worker, kept in memory.
#[derive(Default)]
pub struct MemoryPageRegistry {
    state: RefCell<State>,
}

impl MemoryPageRegistry {
    pub fn new() -> Self {
        MemoryPageRegistry::default()
    }

    /// Forgets everything: PHP registrations belong to one request.
    pub fn clear(&self) {
        *self.state.borrow_mut() = State::default();
    }
}

impl PageRegistry for MemoryPageRegistry {
    fn register(&self, page: AdminPage) -> Result<(), AdminError> {
        let mut state = self.state.borrow_mut();
        state.unregistered.remove(&page.path);
        match state.pages.iter_mut().find(|p| p.path == page.path) {
            Some(existing) => *existing = page,
            None => state.pages.push(page),
        }
        Ok(())
    }

    fn unregister(&self, path: &AdminPath) -> bool {
        let mut state = self.state.borrow_mut();
        state.unregistered.insert(path.clone());
        let before = state.pages.len();
        state.pages.retain(|p| &p.path != path);
        state.pages.len() != before
    }

    fn was_unregistered(&self, path: &AdminPath) -> bool {
        self.state.borrow().unregistered.contains(path)
    }

    fn get(&self, path: &AdminPath) -> Option<AdminPage> {
        self.state
            .borrow()
            .pages
            .iter()
            .find(|p| &p.path == path)
            .cloned()
    }

    fn pages(&self) -> Vec<AdminPage> {
        self.state.borrow().pages.clone()
    }

    fn add_help_tab(&self, path: &AdminPath, tab: HelpTab) -> bool {
        let mut state = self.state.borrow_mut();
        let tabs = state.help.entry(path.clone()).or_default();
        if tabs
            .iter()
            .any(|t| t.id == tab.id && t.context == tab.context)
        {
            return false;
        }
        tabs.push(tab);
        true
    }

    fn remove_help_tab(&self, path: &AdminPath, id: &str, context: AdminContext) -> bool {
        let mut state = self.state.borrow_mut();
        let Some(tabs) = state.help.get_mut(path) else {
            return false;
        };
        let before = tabs.len();
        tabs.retain(|t| !(t.id == id && t.context == context));
        tabs.len() != before
    }

    fn help_tabs(&self, path: &AdminPath, context: AdminContext) -> Vec<HelpTab> {
        let state = self.state.borrow();
        let mut tabs: Vec<HelpTab> = state
            .help
            .get(path)
            .map(|tabs| {
                tabs.iter()
                    .filter(|t| t.context == context)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        // A stable sort keeps registration order within a priority.
        tabs.sort_by_key(|t| t.priority);
        tabs
    }

    fn set_help_sidebar(&self, path: &AdminPath, content: String, context: AdminContext) {
        self.state
            .borrow_mut()
            .sidebars
            .insert((path.clone(), context), content);
    }

    fn help_sidebar(&self, path: &AdminPath, context: AdminContext) -> Option<String> {
        self.state
            .borrow()
            .sidebars
            .get(&(path.clone(), context))
            .cloned()
    }

    fn add_replacement(&self, replacement: ComponentReplacement) {
        self.state.borrow_mut().replacements.push(replacement);
    }

    fn replacements(&self) -> Vec<ComponentReplacement> {
        self.state.borrow().replacements.clone()
    }

    fn add_slot_module(&self, module: SlotModule) {
        self.state.borrow_mut().slots.push(module);
    }

    fn slot_modules(&self) -> Vec<SlotModule> {
        self.state.borrow().slots.clone()
    }
}
