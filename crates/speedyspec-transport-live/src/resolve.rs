//! The call resolver: a JSON-RPC call to the admin route it names, with the method and path filled in.

use std::rc::Rc;

use speedyspec_admin::AdminRouter;
use speedyspec_admin_contracts::{AdminRoute, NAMESPACE, RouteName, RouteRegistry};
use speedyspec_live_contracts::{ResolvedCall, RpcCall, RpcError, codes};
use speedyspec_rest_contracts::RestMethod;

use crate::codec::rpc_error;
use crate::routes::{LIVE_FRAME_ROUTE, LIVE_ROUTE};

/// Resolves calls against the admin routes a worker has registered.
pub struct CallResolver {
    routes: Rc<dyn RouteRegistry>,
    router: AdminRouter,
    hub: Option<String>,
}

impl CallResolver {
    /// A resolver over `routes`.
    pub fn new(routes: Rc<dyn RouteRegistry>) -> Self {
        CallResolver {
            router: AdminRouter::new(routes.clone()),
            routes,
            hub: None,
        }
    }

    /// The resolver, accepting `params.site` when it names `hub`: the hub's own installation id, when the worker has
    /// one. Until connected installations answer live, every other site is refused (ruling L9).
    pub fn with_hub(mut self, hub: Option<String>) -> Self {
        self.hub = hub;
        self
    }

    /// The route `call` names. Unknown routes, and the live routes themselves, are [`codes::METHOD_NOT_FOUND`]; a
    /// method, path or site the route cannot take is [`codes::INVALID_PARAMS`] with `data.reason` naming which. A
    /// `params.site` that is absent, `null` or the hub's installation id is the hub; any other is refused.
    pub fn resolve(&self, call: &RpcCall) -> Result<ResolvedCall, RpcError> {
        let not_found = || rpc_error(codes::METHOD_NOT_FOUND, "Method not found", None);
        if call.method == LIVE_ROUTE || call.method == LIVE_FRAME_ROUTE {
            return Err(not_found());
        }
        let name = RouteName::new(&call.method).map_err(|_| not_found())?;
        let route = self
            .routes
            .routes()
            .into_iter()
            .find(|r| r.name == name)
            .ok_or_else(not_found)?;
        let params = &call.params;
        if let Some(site) = &params.site
            && self.hub.as_deref() != Some(site.as_str())
        {
            return Err(invalid("site"));
        }
        let method = choose_method(&route, params.method)?;
        let path = fill_path(&route.route, |key| params.path.get(key).map(String::as_str))?;
        let path = format!("/{NAMESPACE}{path}");
        match self.router.find(method, &path) {
            Some(found) if found.route.name == route.name => {}
            _ => return Err(invalid("path")),
        }
        Ok(ResolvedCall {
            route: route.name,
            method,
            path,
            query: params.query.clone(),
            body: params.body.clone(),
        })
    }
}

fn invalid(why: &str) -> RpcError {
    rpc_error(codes::INVALID_PARAMS, "Invalid params", Some(why))
}

fn choose_method(route: &AdminRoute, asked: Option<RestMethod>) -> Result<RestMethod, RpcError> {
    match asked {
        Some(method) if route.methods.contains(&method) => Ok(method),
        Some(_) => Err(invalid("method")),
        None => match route.methods.as_slice() {
            [only] => Ok(*only),
            _ => Err(invalid("method")),
        },
    }
}

/// `pattern` with every `(?P<name>...)` group (balanced parentheses, escapes and classes skipped) replaced by the
/// value `lookup(name)` gives. A value that is missing, empty, `.`/`..` or holds `/`, `?`, `#` or `%` is refused.
fn fill_path<'a>(
    pattern: &str,
    lookup: impl Fn(&str) -> Option<&'a str>,
) -> Result<String, RpcError> {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i..].starts_with(&['(', '?', 'P', '<']) {
            let name_start = i + 4;
            let name_end = chars[name_start..]
                .iter()
                .position(|c| *c == '>')
                .map(|p| name_start + p)
                .ok_or_else(|| invalid("path"))?;
            let name: String = chars[name_start..name_end].iter().collect();
            i = group_end(&chars, name_end + 1)?;
            let value = lookup(&name).ok_or_else(|| invalid("path"))?;
            if value.is_empty()
                || value == "."
                || value == ".."
                || value.contains(['/', '?', '#', '%'])
            {
                return Err(invalid("path"));
            }
            out.push_str(value);
        } else if chars[i] == '\\' && chars.get(i + 1).is_some_and(|c| !c.is_alphanumeric()) {
            // An escaped literal (`\(`, `\.`) is the character itself in the path.
            out.push(chars[i + 1]);
            i += 2;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    Ok(out)
}

/// The index after the `)` that closes a group whose body starts at `from`.
fn group_end(chars: &[char], from: usize) -> Result<usize, RpcError> {
    let (mut depth, mut i, mut in_class) = (1usize, from, false);
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '(' if !in_class => depth += 1,
            ')' if !in_class => {
                depth -= 1;
                if depth == 0 {
                    return Ok(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    Err(invalid("path"))
}
