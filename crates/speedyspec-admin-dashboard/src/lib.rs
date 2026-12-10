#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`dashboard_registrar`] registers the three Dashboard pages ([`pages`]) and the five route-method pairs: `dashboard` (GET), `dashboard/quick-draft`
//!   (POST) and `dashboard/news` (GET) as operations, `dashboard/events` (GET and POST) as one plain route that fires
//!   no hook. [`dashboard_operations`] gives the operations' contracts and handlers for the runtime to bind.
//! - [`args`] holds each route's arguments ([`args::dashboard_specs`], ...) and the raw `context` the admin context
//!   flags are set from ([`args::raw_context`]).
//! - [`permissions`] is the controller's `check_dashboard()` ([`permissions::check_dashboard`]) and Quick Draft's
//!   check ([`permissions::check_quick_draft`]).
//! - [`text`] holds the reference's text helpers (`_wp_admin_dashboard_path()`, `_wp_admin_dashboard_text()`).
//! - [`events`] is `wp_admin_get_dashboard_events()` and its view, [`event_dates`] the events' dates and time zones
//!   (`chrono-tz` and ICU4X).
//! - [`news`] is `wp_admin_get_dashboard_news()` and its feeds' items, kept in a transient per user locale.
//! - [`quick_draft`] is `wp_admin_save_dashboard_quick_draft()`: the Quick Draft's save, the drafts list and the next
//!   auto-draft.
//! - [`dashboard`] is `wp_admin_get_dashboard()`: the classic menu, the classic Dashboard screen, the setup, the
//!   layout and the captured plugin widgets; [`core_ids`] the core widgets the detached admin renders itself, and
//!   [`widgets`] each one's data (`_wp_admin_dashboard_widget_data()`); [`welcome`] the Welcome panel and the admin
//!   email reminder, [`screen_options`] the Screen Options and [`help`] what the help depends on.
//!
//! Every route starts as [`begin`] does: the admin context flags (`ContentHelpers::define_admin_context`), then its
//! arguments; then its permission check.
//!
//! Patterns: Ports and Adapters (every dependency is a port in `ContentPorts`); Service Locator, optional (the ports
//! are resolved per request by the factory the registrar is given); Interpreter (each route's argument list, read by
//! `speedyspec_admin_content::parse_args`); Transaction Script (one per reference admin function).

pub mod args;
pub mod core_ids;
pub mod dashboard;
pub mod event_dates;
pub mod events;
pub mod help;
pub mod news;
pub mod pages;
pub mod permissions;
pub mod quick_draft;
pub mod screen_options;
pub mod text;
pub mod welcome;
pub mod widgets;

use std::rc::Rc;

use speedyspec_admin_content::errors::{checked, require};
use speedyspec_admin_content::{
    ArgSpec, Args, ContentOperation, ContentPorts, ContentPortsFactory, operation, parse_args,
    route_name,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AdminRoute, PlainRouteHandler, Registrar, RouteHandler,
};
use speedyspec_operation_contracts::Kind;
use speedyspec_rest_contracts::RestMethod;

use events::{dashboard_events, events_view};
use permissions::{check_dashboard, check_quick_draft};
use speedyspec_admin_shell::errors::error;
use speedyspec_operation_contracts::Value;

/// `dashboard/events`: `GET` gives the WordPress Events on load, `POST` searches a city's (a plain route).
pub const EVENTS: &str = "ss-admin-api/dashboard-events";
/// `GET dashboard`: the Dashboard's data (an operation).
pub const DASHBOARD: &str = "ss-admin-api/dashboard";
/// `POST dashboard/quick-draft`: saves a Quick Draft (an operation).
pub const QUICK_DRAFT: &str = "ss-admin-api/dashboard-quick-draft";
/// `GET dashboard/news`: the WordPress News feeds (an operation).
pub const NEWS: &str = "ss-admin-api/dashboard-news";

/// What `GET dashboard` fires, in order: `wp_parse_str` (the controller parses `path`), the menu (`admin_menu`, or
/// `network_admin_menu`/`user_admin_menu` in their contexts) and `admin_init`, the screen, the setup and the meta
/// boxes, then the core widgets' hooks and the screen options'. The screen's own hooks that fire inside the
/// `DashboardSetup` adapter are listed where the recordings show them: `default_hidden_meta_boxes` and
/// `hidden_meta_boxes` after the meta boxes, `manage_dashboard_columns` and `screen_settings` before the Screen
/// Options.
const DASHBOARD_HOOKS: &[&str] = &[
    "wp_parse_str",
    "_admin_menu",
    "admin_menu",
    "network_admin_menu",
    "user_admin_menu",
    "admin_init",
    "current_screen",
    "wp_dashboard_setup",
    "wp_dashboard_widgets",
    "wp_network_dashboard_setup",
    "wp_network_dashboard_widgets",
    "wp_user_dashboard_setup",
    "wp_user_dashboard_widgets",
    "do_meta_boxes",
    "default_hidden_meta_boxes",
    "hidden_meta_boxes",
    "browse-happy-notice",
    "dashboard_glance_items",
    "privacy_on_link_title",
    "privacy_on_link_text",
    "rightnow_end",
    "activity_box_end",
    "update_right_now_text",
    "wpmuadminresult",
    "mu_rightnow_end",
    "mu_activity_box_end",
    "dashboard_recent_posts_query_args",
    "loop_no_results",
    "loop_start",
    "the_post",
    "loop_end",
    "the_title",
    "comment_row_actions",
    "comment_author_link_rel",
    "get_avatar_comment_types",
    "get_avatar",
    "get_comment_author_link",
    "comment_excerpt",
    "wp_count_comments",
    "comment_status_links",
    "views_dashboard",
    "wp_editor_settings",
    "quicktags_settings",
    "enter_title_here",
    "dashboard_recent_drafts_query_args",
    "screen_layout_columns",
    // The Welcome panel; `screen_options_show_screen` fires before it instead when a `welcome` argument is given.
    "welcome_panel",
    "admin_email_remind_interval",
    "human_time_diff",
    "manage_dashboard_columns",
    "screen_settings",
    "screen_options_show_screen",
    // The help's version page.
    "clean_url",
    "sanitize_title",
];

/// What `POST dashboard/quick-draft` fires itself (the default post and save hooks fire inside `PostEditing`).
const QUICK_DRAFT_HOOKS: &[&str] = &["dashboard_recent_drafts_query_args"];

/// What `GET dashboard/news` fires, in order, on a cache miss only.
const NEWS_HOOKS: &[&str] = &[
    "dashboard_primary_link",
    "dashboard_primary_feed",
    "dashboard_primary_title",
    "dashboard_secondary_link",
    "dashboard_secondary_feed",
    "dashboard_secondary_title",
    "dashboard_secondary_items",
];

/// The Dashboard routes, registered at the start of every request. `dashboard/events` is one plain route whose
/// handler answers `GET` and `POST` ([`Events`]), so it keeps one name; the others are operations.
pub fn dashboard_registrar(ports: ContentPortsFactory) -> Registrar {
    Rc::new(move |pages, routes| {
        pages::register_dashboard_pages(pages, &ports);
        let operation_route =
            |name: &str, route: &str, method: RestMethod, hooks: &[&str]| AdminRoute {
                name: route_name(name),
                route: route.to_owned(),
                methods: vec![method],
                handler: RouteHandler::Operation(name.into()),
                capability: None,
                hooks: hooks.iter().map(|h| (*h).to_owned()).collect(),
            };
        for route in [
            operation_route(DASHBOARD, "/dashboard", RestMethod::Get, DASHBOARD_HOOKS),
            operation_route(
                QUICK_DRAFT,
                "/dashboard/quick-draft",
                RestMethod::Post,
                QUICK_DRAFT_HOOKS,
            ),
            AdminRoute {
                name: route_name(EVENTS),
                route: "/dashboard/events".to_owned(),
                methods: vec![RestMethod::Get, RestMethod::Post],
                handler: RouteHandler::Plain(Rc::new(Events {
                    ports: ports.clone(),
                })),
                capability: None,
                hooks: Vec::new(),
            },
            operation_route(NEWS, "/dashboard/news", RestMethod::Get, NEWS_HOOKS),
        ] {
            // The area's own patterns always compile.
            let _ = routes.register(route);
        }
    })
}

/// The Dashboard routes that are operations, their contracts and handlers: `dashboard`, `dashboard/quick-draft` and
/// `dashboard/news`, none with a path parameter.
pub fn dashboard_operations(ports: ContentPortsFactory) -> Vec<ContentOperation> {
    vec![
        operation(
            DASHBOARD,
            Kind::Query,
            "Dashboard",
            "Answers the Dashboard's data: its boxes and layout, the core widgets' data and what the other widgets print.",
            &[],
            Rc::new(GetDashboard {
                ports: ports.clone(),
            }),
        ),
        operation(
            QUICK_DRAFT,
            Kind::Command,
            "Save a Quick Draft",
            "Saves the Dashboard's Quick Draft and answers the drafts list.",
            &[],
            Rc::new(QuickDraft {
                ports: ports.clone(),
            }),
        ),
        operation(
            NEWS,
            Kind::Query,
            "WordPress News",
            "Answers the WordPress News feeds of the Events and News widget.",
            &[],
            Rc::new(News { ports }),
        ),
    ]
}

/// How every Dashboard route starts: the admin context flags from the request's raw `context`
/// (`wp_admin_maybe_define_admin_context()`, before anything else), then the route's arguments, checked as the REST
/// server checks them. `Err` is the 400 reply.
pub fn begin(p: &ContentPorts, call: &AdminCall, specs: &[ArgSpec]) -> Result<Args, AdminReply> {
    p.helpers
        .define_admin_context(args::raw_context(call).as_deref());
    parse_args(p, call, specs)
}

/// `GET dashboard`.
struct GetDashboard {
    ports: ContentPortsFactory,
}

impl PlainRouteHandler for GetDashboard {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match begin(&p, call, &args::dashboard_specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let context = args::context_of(&args);
        check_dashboard(&p, call.user, context)?;
        // The controller's `wp_parse_str( wp_parse_url( $path, PHP_URL_QUERY ), $query )`: its filter fires here, on
        // every request, before the Dashboard's data; a callback that died or threw ends the request.
        let query = p
            .helpers
            .wp_parse_str(dashboard::path_query(args.str("path").unwrap_or_default()));
        let query = checked(&p, Ok(query))?;
        Ok(AdminReply::ok(dashboard::get_dashboard(
            &p, call, context, &query,
        )?))
    }
}

/// `POST dashboard/quick-draft`.
struct QuickDraft {
    ports: ContentPortsFactory,
}

impl PlainRouteHandler for QuickDraft {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match begin(&p, call, &args::quick_draft_specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_quick_draft(&p, call.user)?;
        // Every area the save calls, before it changes anything.
        require(&p.posts, "posts")?;
        require(&p.post_query, "posts")?;
        require(&p.post_editing, "post-editing")?;
        // Signed in: `check_quick_draft()` answered 401 otherwise.
        let user = call.user.unwrap_or_default();
        Ok(AdminReply::ok(quick_draft::save_dashboard_quick_draft(
            &p,
            user,
            args.str("title").unwrap_or_default(),
            args.str("content").unwrap_or_default(),
            args.int("postId").unwrap_or(0),
        )?))
    }
}

/// `dashboard/events`: `GET` (on load) and `POST` (a search, `location` required).
struct Events {
    ports: ContentPortsFactory,
}

impl PlainRouteHandler for Events {
    /// `get_events()` (`GET`) and `search_events()` (`POST`), after the arguments and `check_dashboard()`. Unbound,
    /// the load answers the view of an empty response with `"unavailable": ["community-events"]` (a read), a search
    /// 501 `community-events`.
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        // The route is registered for `GET` and `POST` only.
        let search = call.method == RestMethod::Post;
        let args = match begin(&p, call, &args::events_specs(search)) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_dashboard(&p, call.user, args::context_of(&args))?;
        // Signed in: `check_dashboard()` answered 401 otherwise.
        let user = call.user.unwrap_or_default();
        let timezone = args.str("timezone").unwrap_or_default();
        if !search {
            if p.community_events.is_none() {
                let mut view =
                    events_view(&Value::map(Vec::<(&str, Value)>::new()), "app", Vec::new())
                        .to_value();
                if let Value::Map(map) = &mut view {
                    map.insert(
                        "unavailable".to_owned(),
                        Value::List(vec![Value::from(events::AREA)]),
                    );
                }
                return Ok(AdminReply::ok(view));
            }
            return Ok(AdminReply::ok(
                dashboard_events(&p, user, timezone, "")?.to_value(),
            ));
        }
        // `trim( (string) $request['location'] )`: the argument is a string.
        let location = args
            .str("location")
            .unwrap_or_default()
            .trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b']);
        // As dashboard.js: a search made only of spaces is not made.
        if location.is_empty() {
            return Err(error(
                "rest_invalid_param",
                p.helpers
                    .translate("Enter your closest city to find nearby events."),
                400,
            ));
        }
        Ok(AdminReply::ok(
            dashboard_events(&p, user, timezone, location)?.to_value(),
        ))
    }
}

/// `GET dashboard/news`: `get_news()` after the arguments and `check_dashboard()` ([`news::dashboard_news`]).
struct News {
    ports: ContentPortsFactory,
}

impl PlainRouteHandler for News {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match begin(&p, call, &args::news_specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        check_dashboard(&p, call.user, args::context_of(&args))?;
        Ok(AdminReply::ok(news::dashboard_news(&p)?))
    }
}
