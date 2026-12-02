//! The in-memory route registry.

use std::cell::{Cell, RefCell};

use regex::bytes::Regex;
use speedyspec_admin_contracts::{AdminError, AdminRoute, NAMESPACE, RouteName, RouteRegistry};

/// The compiled pattern of `route`: anchored, case-insensitive, an optional trailing slash, as REST routes match.
///
/// WordPress matches routes with PCRE without `/u`: bytes, with ASCII classes and ASCII case folding. This is a
/// byte regex with Unicode mode off to match: `\d` and `\w` are ASCII, `(?i)` folds ASCII only (the Kelvin sign is
/// not `k`, nor U+017F `s`), and `[^/]` is allowed.
pub(crate) fn compile(route: &str) -> Result<Regex, regex::Error> {
    Regex::new(&format!("(?i-u)^/{NAMESPACE}{route}/?$"))
}

/// The admin routes of one worker, kept in memory.
#[derive(Default)]
pub struct MemoryRouteRegistry {
    routes: RefCell<Vec<AdminRoute>>,
    generation: Cell<u64>,
}

impl MemoryRouteRegistry {
    pub fn new() -> Self {
        MemoryRouteRegistry::default()
    }

    /// Forgets every route: PHP registrations belong to one request.
    pub fn clear(&self) {
        self.routes.borrow_mut().clear();
        self.bump();
    }

    fn bump(&self) {
        self.generation.set(self.generation.get() + 1);
    }
}

impl RouteRegistry for MemoryRouteRegistry {
    fn register(&self, route: AdminRoute) -> Result<(), AdminError> {
        if !route.route.starts_with('/') {
            return Err(AdminError::InvalidRoute(format!(
                "{} must start with '/'",
                route.route
            )));
        }
        compile(&route.route).map_err(|err| AdminError::InvalidRoute(err.to_string()))?;
        let mut routes = self.routes.borrow_mut();
        match routes.iter_mut().find(|r| r.name == route.name) {
            Some(existing) => *existing = route,
            None => routes.push(route),
        }
        drop(routes);
        self.bump();
        Ok(())
    }

    fn unregister(&self, name: &RouteName) -> bool {
        let mut routes = self.routes.borrow_mut();
        let before = routes.len();
        routes.retain(|r| &r.name != name);
        let removed = routes.len() != before;
        drop(routes);
        if removed {
            self.bump();
        }
        removed
    }

    fn routes(&self) -> Vec<AdminRoute> {
        self.routes.borrow().clone()
    }

    fn generation(&self) -> u64 {
        self.generation.get()
    }
}
