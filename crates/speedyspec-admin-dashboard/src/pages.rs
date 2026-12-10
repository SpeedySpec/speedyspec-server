//! The Dashboard pages, as `_wp_admin_register_core_pages()` registers them (core-pages.php): `index.php` (`read`),
//! `network/index.php` (`manage_network`, with the network Right Now part) and `user/index.php` (`exist`), each with
//! `_wp_admin_dashboard_page_data()` as its data. `check_dashboard()` finds the context's page here.
//!
//! Only what the registry needs is registered, for PHP's registration of a page to replace (a later registration of a
//! path replaces the page): the classic screen's `screen_setup`, `screen_scripts` and `screen_render` stay PHP's.
//!
//! Patterns: Strategy ([`DashboardPage`], the pages' data source).

use std::rc::Rc;

use speedyspec_admin_content::ContentPortsFactory;
use speedyspec_admin_content::errors::checked;
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminPath, AdminReply, ComponentId, ContractId,
    PageData, PageDataSource, PageRegistry,
};
use speedyspec_operation_contracts::Value;

use crate::{args, dashboard};

/// The parts every Dashboard page is served, in the reference's order.
const PARTS: &[&str] = &[
    "core/dashboard-welcome",
    "core/dashboard-browser-nag",
    "core/dashboard-php-nag",
    "core/dashboard-site-health",
    "core/dashboard-at-a-glance",
    "core/dashboard-activity",
    "core/dashboard-recent-comments",
    "core/dashboard-quick-draft",
    "core/dashboard-events-news",
];

/// The part only the network Dashboard is served.
const NETWORK_RIGHT_NOW: &str = "core/dashboard-network-right-now";

/// Registers the three Dashboard pages, in every context, as core does on `init`.
pub fn register_dashboard_pages(pages: &dyn PageRegistry, ports: &ContentPortsFactory) {
    let source: Rc<dyn PageDataSource> = Rc::new(DashboardPage {
        ports: ports.clone(),
    });
    for (path, capability, network) in [
        ("index.php", "read", false),
        ("network/index.php", "manage_network", true),
        ("user/index.php", "exist", false),
    ] {
        let path = AdminPath::new(path).expect("the Dashboard paths are valid");
        let mut parts: Vec<&str> = PARTS.to_vec();
        if network {
            parts.push(NETWORK_RIGHT_NOW);
        }
        // The registry accepts every page. The title is English on purpose: registrars run as the request starts,
        // before `init` loads translations, and `_wp_admin_register_core_pages()` (on `init`) registers the page
        // again with `__( 'Dashboard' )`, which replaces the title and keeps this data (R12).
        let _ = pages.register(AdminPage {
            path,
            title: "Dashboard".into(),
            capability: capability.into(),
            capability_filter: None,
            component: ComponentId::new("core/dashboard").expect("the component id is valid"),
            module: None,
            menu: None,
            menu_current: None,
            text_domains: vec!["default".into()],
            script_translations: ["postbox", "dashboard", "site-health"]
                .map(str::to_owned)
                .to_vec(),
            parts: parts
                .into_iter()
                .map(|part| ContractId::new(part).expect("the part ids are valid"))
                .collect(),
            data: PageData::Source(source.clone()),
            writes: Vec::new(),
            // A widget's "Configure" form (`?edit=`) stays on the classic screen.
            legacy_queries: vec![("edit".into(), None)],
            screen_setup: None,
            screen_scripts: None,
            screen_render: None,
        });
    }
}

/// `_wp_admin_dashboard_page_data( $request )`: the Dashboard of the request's `context` (`site` when it is not a
/// string) for the query of its `path`. The router has checked that the user may open the page.
pub struct DashboardPage {
    pub ports: ContentPortsFactory,
}

impl PageDataSource for DashboardPage {
    fn data(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        p.helpers
            .define_admin_context(args::raw_context(call).as_deref());
        // `wp_admin_get_dashboard()` takes any other string as `site`.
        let context = match call.query.get("context") {
            Some(Value::String(context)) => AdminContext::parse(context).unwrap_or_default(),
            _ => AdminContext::Site,
        };
        // Only a string `path` is parsed: its `wp_parse_str` filter fires then, else the query is empty.
        let query = match call.query.get("path") {
            Some(Value::String(path)) => {
                let query = p.helpers.wp_parse_str(dashboard::path_query(path));
                checked(&p, Ok(query))?
            }
            _ => Value::map(Vec::<(&str, Value)>::new()),
        };
        Ok(AdminReply::ok(dashboard::get_dashboard(
            &p, call, context, &query,
        )?))
    }
}
