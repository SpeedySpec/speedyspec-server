//! The `tokens` routes at the PHP edge: the caller's API tokens over the tokens contracts' `ApiTokens` port, resolved
//! as each request starts (unbound: 501 area `tokens`), registered in every admin API app so an installation's own
//! admin can give a hub a token.
//!
//! Patterns: Registrar (the routes, over ports resolved as each request starts).

use std::rc::Rc;

use speedyspec_admin::optional_port;
use speedyspec_admin_contracts::Registrar;
use speedyspec_admin_members::TokensPorts;
use speedyspec_container::Container;
use speedyspec_wp_tokens_contracts::{API_TOKENS, ApiTokens};

/// The `tokens` routes, over the `ApiTokens` bound as each request starts.
pub(crate) fn registrar(container: Rc<Container>) -> Registrar {
    Rc::new(move |pages, routes| {
        let ports = TokensPorts {
            tokens: optional_port::<dyn ApiTokens>(&container, API_TOKENS)
                .ok()
                .flatten(),
            is_super_admin: Rc::new(crate::members::is_super_admin),
            // A token's request, at the hub or carried to a member: neither manages tokens.
            token_request: Rc::new(|| crate::auth::request_token_scopes().is_some()),
            now: Rc::new(unix_now),
        };
        speedyspec_admin_members::tokens_registrar(ports)(pages, routes);
    })
}

/// Unix seconds now.
fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}
