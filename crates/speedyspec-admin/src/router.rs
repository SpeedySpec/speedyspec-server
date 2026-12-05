//! The admin router: finds the admin route for a method and REST path.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use regex::bytes::Regex;
use speedyspec_admin_contracts::{AdminRoute, RouteRegistry};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;

use crate::routes::compile;

/// A matched route and its named path parameters.
#[derive(Clone, Debug)]
pub struct RouteMatch {
    pub route: AdminRoute,
    pub path_params: BTreeMap<String, Value>,
}

struct Compiled {
    generation: u64,
    routes: Vec<(Regex, AdminRoute)>,
}

/// Matches requests against a [`RouteRegistry`], compiling its patterns again only when the registry changes.
pub struct AdminRouter {
    routes: Rc<dyn RouteRegistry>,
    compiled: RefCell<Option<Compiled>>,
}

impl AdminRouter {
    pub fn new(routes: Rc<dyn RouteRegistry>) -> Self {
        AdminRouter {
            routes,
            compiled: RefCell::new(None),
        }
    }

    /// The route for `method` at `path`, the REST route as `speedyspec-rest` sees it (`/ss-admin-api/v1/terms/12`).
    /// `HEAD` matches `GET` routes. A path whose route does not take `method` is `None`.
    pub fn find(&self, method: RestMethod, path: &str) -> Option<RouteMatch> {
        let method = if method == RestMethod::Head {
            RestMethod::Get
        } else {
            method
        };
        let generation = self.routes.generation();
        let mut compiled = self.compiled.borrow_mut();
        if compiled.as_ref().is_none_or(|c| c.generation != generation) {
            let routes = self
                .routes
                .routes()
                .into_iter()
                .filter_map(|route| compile(&route.route).ok().map(|re| (re, route)))
                .collect();
            *compiled = Some(Compiled { generation, routes });
        }
        let compiled = compiled.as_ref()?;
        compiled.routes.iter().find_map(|(re, route)| {
            if !route.methods.contains(&method) {
                return None;
            }
            let captures = re.captures(path.as_bytes())?;
            let path_params = re
                .capture_names()
                .flatten()
                .filter_map(|name| {
                    captures.name(name).map(|m| {
                        (
                            name.to_owned(),
                            Value::from(String::from_utf8_lossy(m.as_bytes()).into_owned()),
                        )
                    })
                })
                .collect();
            Some(RouteMatch {
                route: route.clone(),
                path_params,
            })
        })
    }
}
