//! The registry of field sources the replay reads current values through.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin_contracts::RouteName;
use speedyspec_admin_journal_contracts::{FieldSource, FieldSources};

/// Registry: the [`FieldSource`] of each route, held in memory for the life of the worker. Areas register theirs
/// when they bind; a route with none cannot merge offline edits (its entries with a `base` are refused).
#[derive(Default)]
pub struct MemoryFieldSources {
    sources: RefCell<BTreeMap<RouteName, Rc<dyn FieldSource>>>,
}

impl FieldSources for MemoryFieldSources {
    fn register(&self, route: RouteName, source: Rc<dyn FieldSource>) {
        self.sources.borrow_mut().insert(route, source);
    }

    fn source(&self, route: &RouteName) -> Option<Rc<dyn FieldSource>> {
        self.sources.borrow().get(route).cloned()
    }
}
