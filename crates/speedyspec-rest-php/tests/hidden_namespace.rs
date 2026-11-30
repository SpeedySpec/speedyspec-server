//! A hidden namespace: a worker that does not serve the admin API answers none of ss-admin-api/v1, whether the
//! operation's binding is its default or explicit, and does not list the namespace in its index.

mod support;

use std::rc::Rc;

use speedyspec_operation_php::{FixedSiteKey, SiteId};
use speedyspec_rest::RouteMatch;
use speedyspec_rest_contracts::RestMethod;
use support::*;

const PLUGIN: &str = r#"
use SpeedySpec\Operation\{S, Operation, Handler};
use SpeedySpec\Rest\Rest;
function hidden_ok( array $input, $caller ): array { return []; }
function hidden_init(): void {
    Operation::command( 'ss-admin-api/settings-update' )->input( null, S::object( [] ) )->output( null, S::object( [] ) )->public()->register();
    Handler::for( 'ss-admin-api/settings-update', 'hidden_ok' );
    Operation::query( 'acme/stats' )->input( null, S::object( [] ) )->output( null, S::object( [] ) )->public()->register();
    Handler::for( 'acme/stats', 'hidden_ok' );
    Rest::bind( 'acme/stats' )->route( 'ss-admin-api/v1', '/acme-stats' )->methods( 'GET' );
    Operation::query( 'svc/ping' )->input( null, S::object( [] ) )->output( null, S::object( [] ) )->public()->register();
    Handler::for( 'svc/ping', 'hidden_ok' );
}
add_action( 'wp_operations_init', 'hidden_init' );
"#;

fn main() {
    let b = boot_with(
        Rc::new(FixedSiteKey(SiteId {
            blog: 1,
            fingerprint: String::new(),
        })),
        |service| service.with_hidden_namespace("ss-admin-api/v1"),
    );
    load_release(&b.php);
    load(&b.php, PLUGIN);
    load(&b.php, "do_action( 'init' );");
    let server = b.service.server().expect("a server");

    let default = server
        .table()
        .find(RestMethod::Post, "/ss-admin-api/v1/settings-update");
    check(
        "default_binding_hidden",
        matches!(default, RouteMatch::NoRoute),
        &default,
    );
    let explicit = server
        .table()
        .find(RestMethod::Get, "/ss-admin-api/v1/acme-stats");
    check(
        "explicit_binding_hidden",
        matches!(explicit, RouteMatch::NoRoute),
        &explicit,
    );
    let namespaces = speedyspec_rest::index::namespaces(server.table());
    check(
        "index_omits_namespace",
        !namespaces.iter().any(|n| n == "ss-admin-api/v1")
            && namespaces.iter().any(|n| n == "svc/v1"),
        &namespaces,
    );
    let other = server.table().find(RestMethod::Get, "/svc/v1/ping");
    check(
        "other_namespaces_served",
        matches!(other, RouteMatch::Found { .. }),
        &other,
    );
}
