//! The Dashboard routes, in two groups, on the shell bench's model. Reported, never a gate: nothing asserts on the
//! numbers.
//!
//! - `in-process` (pure Rust, the shared fakes of `speedyspec-admin-content-testing`, no PHP): `format_events` of 50
//!   events across five zones (ten per zone, the browser's zone given as the identifier, the last one empty so the
//!   site's zone is used); `site_health_progress` over 100 count triples; `events_view` over the four views (near
//!   you, near a city, an unknown city, an error); and the `GET dashboard` assembly through the route's handler, with
//!   a fake `DashboardSetup` holding 12 widgets (the eight core widgets of the site Dashboard with core's callbacks,
//!   four plugin boxes captured), a new set of fakes, the operation's handler and the request built per sample
//!   outside the timing. It runs in the parent process before the two sides below; set
//!   `SPEEDYSPEC_BENCH_SKIP_IN_PROCESS` to skip it.
//! - `stock-vs-runtime`: stock WordPress's `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, over the same MySQL
//!   data, through the content benches' shared harness (see it for what each side runs and the environment,
//!   `SPEEDYSPEC_BENCH_*`). The cases:
//!   - the four signed-out 401s (`GET dashboard`, `POST dashboard/quick-draft`, `GET dashboard/events`,
//!     `GET dashboard/news`) and `GET dashboard?context=acme` (400 `rest_invalid_param`, before the permission
//!     check), which both sides answer in full;
//!   - signed in as the administrator, `GET dashboard`, `GET dashboard/events` and `GET dashboard/news`: the worker
//!     has no `dashboard`, `community-events` or `feeds` area bound and answers the defaults with `unavailable`
//!     (Rulings D2 and D4), so these rows are "partial". `GET dashboard/news` is the exception once the shared
//!     database holds the news transient (stock's first request stores it): D4 answers a cache hit as stored, so both
//!     sides then serve the same cached feeds;
//!   - signed in, `POST dashboard/events` (a search) and `POST dashboard/quick-draft` with an empty draft (the notice,
//!     which changes no row on stock): the worker answers 501 (`community-events`, `post-editing`), so its side is
//!     "unavailable" and only stock is timed.
//!
//!   `GET dashboard`'s URLs follow the admin base (Ruling R5): root-relative with none or with the stock site's
//!   `<url>/wp-admin/` in `SPEEDYSPEC_BENCH_ADMIN_BASE` (as the parity scenarios send `X-SS-Admin-Base`), so both
//!   sides answer root-relative URLs; absolute for a base on another origin.
//!
//!   The Dashboard's outbound requests (WordPress Events, the news feeds, Browse Happy, Serve Happy) are answered by
//!   the `dashboard-http-stub` fixture on both sides: `SPEEDYSPEC_BENCH_PLUGINS` defaults to it, sent as
//!   `X-Parity-Plugins`, which the recorder loads from the site's `parity-plugins`. The stock site must come from
//!   `fixtures/recording/content/` (record.sh's setup and seed.sh, which copy the plugin and store update checks dated
//!   2100), so stock never calls wordpress.org. Stock caches the stub's answers (`community-events-*`,
//!   `dash_v2_feeds_*`, `php_check_*` transients), so its warm `GET dashboard/events` and `GET dashboard/news` rows are
//!   cache hits after the first sample; compare them with an uncached SpeedySpec row only after matching the cache.

#[path = "../../speedyspec-admin-parity/benches/content/mod.rs"]
mod content;

use std::hint::black_box;
use std::rc::Rc;
use std::time::Duration;

use content::Case;
use criterion::{BatchSize, Criterion};
use speedyspec_admin_content::ContentHelpers;
use speedyspec_admin_content_testing::{World, call, dashboard_page, s};
use speedyspec_admin_contracts::{AdminCall, PageRegistry, PlainRouteHandler};
use speedyspec_admin_dashboard::event_dates::format_events;
use speedyspec_admin_dashboard::events::events_view;
use speedyspec_admin_dashboard::widgets::site_health::site_health_progress;
use speedyspec_admin_dashboard::{DASHBOARD, dashboard_operations};
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_dashboard_contracts::{CapturedBox, MetaBoxContext, MetaBoxEntry};

const CASES: [Case; 10] = [
    Case {
        name: "dashboard-signed-out",
        method: "GET",
        route: "/dashboard",
        query: "",
        body: "",
        before: "",
        signed_out: true,
        status: 401,
    },
    Case {
        name: "quick-draft-signed-out",
        method: "POST",
        route: "/dashboard/quick-draft",
        query: "",
        body: r#"{"title":"Signed Out"}"#,
        before: "",
        signed_out: true,
        status: 401,
    },
    Case {
        name: "events-signed-out",
        method: "GET",
        route: "/dashboard/events",
        query: "",
        body: "",
        before: "",
        signed_out: true,
        status: 401,
    },
    Case {
        name: "news-signed-out",
        method: "GET",
        route: "/dashboard/news",
        query: "",
        body: "",
        before: "",
        signed_out: true,
        status: 401,
    },
    Case {
        name: "dashboard-context-acme",
        method: "GET",
        route: "/dashboard",
        query: "context=acme",
        body: "",
        before: "",
        signed_out: false,
        status: 400,
    },
    Case {
        name: "dashboard",
        method: "GET",
        route: "/dashboard",
        query: "",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "events-load",
        method: "GET",
        route: "/dashboard/events",
        query: "timezone=America%2FChicago",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "news",
        method: "GET",
        route: "/dashboard/news",
        query: "",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "events-search",
        method: "POST",
        route: "/dashboard/events",
        query: "",
        body: r#"{"location":"Chicago","timezone":"Asia/Tokyo"}"#,
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "quick-draft-empty",
        method: "POST",
        route: "/dashboard/quick-draft",
        query: "",
        body: r#"{"title":"   ","content":"0"}"#,
        before: "",
        signed_out: false,
        status: 200,
    },
];

/// The five zones the events are formatted in; the empty one is the site's.
const ZONES: [&str; 5] = [
    "America/Chicago",
    "Asia/Tokyo",
    "Asia/Kathmandu",
    "Europe/Paris",
    "",
];

/// Ten events as the events API sends them: meetups and WordCamps, single-day, over two days and across a month end.
fn events() -> Vec<Value> {
    // 2031-03-04 18:00 UTC.
    let base = 1_930_500_000_i64;
    (0..10)
        .map(|i| {
            let start = base + i * 86_400 * 3;
            let end = match i % 3 {
                0 => start + 2 * 3600,
                1 => start + 86_400,
                _ => start + 86_400 * 28,
            };
            Value::map([
                ("type", s(if i % 2 == 0 { "meetup" } else { "wordcamp" })),
                ("title", s("Event &amp; more")),
                ("url", s("https://example.org/event")),
                ("meetup", s("")),
                ("meetup_url", s("")),
                ("date", s("")),
                ("end_date", s("")),
                ("start_unix_timestamp", Value::Int(start)),
                ("end_unix_timestamp", Value::Int(end)),
                (
                    "location",
                    Value::map([
                        ("location", s("Chicago, IL, USA")),
                        ("country", s("US")),
                        ("latitude", Value::Float(41.8)),
                        ("longitude", Value::Float(-87.6)),
                    ]),
                ),
            ])
        })
        .collect()
}

/// The 100 Site Health count triples `(good, recommended, critical)`, none counted among them.
fn triples() -> Vec<(i64, i64, i64)> {
    (0..100).map(|i| (i % 25, (i / 4) % 7, i % 3)).collect()
}

/// The four events responses the view reads: located by address, by a city, an unknown city, an error.
fn responses() -> Vec<(Value, &'static str)> {
    let location =
        |key: &str, value: &str| Value::map([("location", Value::map([(key, s(value))]))]);
    vec![
        (location("ip", "203.0.113.0"), "load"),
        (
            Value::map([(
                "location",
                Value::map([
                    ("description", s("Chicago")),
                    ("latitude", Value::Float(41.8)),
                ]),
            )]),
            "user",
        ),
        (Value::map([("unknownCity", s("Atlantis"))]), "user"),
        (Value::map([("error", Value::Bool(true))]), "user"),
    ]
}

/// User 1 allowed what the site Dashboard's widgets check, with the Dashboard's pages registered, the widgets' areas
/// bound, and 12 boxes: the eight core widgets of the site Dashboard with core's callbacks, then four plugin boxes.
fn dashboard_world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&[
        "read",
        "exist",
        "edit_posts",
        "edit_pages",
        "moderate_comments",
        "edit_comment",
        "update_core",
        "install_plugins",
        "view_site_health_checks",
    ]);
    world
        .pages
        .register(dashboard_page("index.php", "read", None))
        .expect("the Dashboard's page");
    world.bind(&[
        "dashboard",
        "happy-checks",
        "comments",
        "post-query",
        "post-editing",
        "community-events",
        "feeds",
        "avatars",
    ]);
    *world.editing.posts.borrow_mut() = Some(world.posts.clone());
    let entry = |id: &str, callback: &str| MetaBoxEntry {
        id: id.to_owned(),
        callback: Some(callback.to_owned()),
    };
    let plugins = ["acme_stats", "acme_news", "acme_tasks", "acme_status"];
    *world.dashboard.contexts.borrow_mut() = Some(Ok(vec![
        MetaBoxContext {
            context: "normal".to_owned(),
            entries: vec![
                entry("dashboard_browser_nag", "wp_dashboard_browser_nag"),
                entry("dashboard_php_nag", "wp_dashboard_php_nag"),
                entry("dashboard_site_health", "wp_dashboard_site_health"),
                entry("dashboard_right_now", "wp_dashboard_right_now"),
                entry("dashboard_activity", "wp_dashboard_site_activity"),
                entry("acme_stats", "acme_stats_widget"),
                entry("acme_news", "acme_news_widget"),
            ],
        },
        MetaBoxContext {
            context: "side".to_owned(),
            entries: vec![
                entry(
                    "dashboard_recent_comments",
                    "wp_dashboard_recent_comments_widget",
                ),
                entry("dashboard_quick_press", "wp_dashboard_quick_press"),
                entry("dashboard_primary", "wp_dashboard_events_news"),
                entry("acme_tasks", "acme_tasks_widget"),
                entry("acme_status", "acme_status_widget"),
            ],
        },
    ]));
    *world.dashboard.captured.borrow_mut() = plugins
        .iter()
        .map(|id| CapturedBox {
            id: (*id).to_owned(),
            html: format!("<div class=\"{id}\"><p>Acme</p><ul><li>One</li><li>Two</li></ul></div>"),
            error: false,
            configurable: *id == "acme_tasks",
        })
        .collect();
    Rc::new(world)
}

/// A fresh `dashboard_world()`, the `GET dashboard` operation's handler over it and the request (as user 1): what one
/// timed sample is given, built outside the timing.
fn dashboard_setup() -> (Rc<World>, Rc<dyn PlainRouteHandler>, AdminCall) {
    let world = dashboard_world();
    let handler = dashboard_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == DASHBOARD)
        .expect("the dashboard operation")
        .handler;
    let mut request = call(Value::map(Vec::<(&str, Value)>::new()), &[], &[]);
    request.method = RestMethod::Get;
    request
        .headers
        .insert("user_agent".to_owned(), vec!["ParityAgent/1.0".to_owned()]);
    (world, handler, request)
}

/// `GET dashboard` through the route's operation handler; the answer's body.
fn get_dashboard(handler: &dyn PlainRouteHandler, request: &AdminCall) -> Value {
    let reply = handler.handle(request).expect("the dashboard");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    reply.body
}

fn count(value: &Value, key: &str) -> usize {
    match value.get(key) {
        Some(Value::Map(map)) => map.len(),
        _ => 0,
    }
}

fn in_process() {
    let mut c = Criterion::default()
        .warm_up_time(Duration::from_millis(500))
        .measurement_time(Duration::from_secs(3))
        .configure_from_args();
    let mut group = c.benchmark_group("in-process");

    let world = World::default();
    let helpers = world.helpers.clone();
    let site = helpers.site_timezone();
    let events = events();
    group.bench_function("format_events/50-events-5-zones", |b| {
        b.iter(|| {
            for zone in ZONES {
                black_box(format_events(
                    helpers.as_ref(),
                    black_box(&events),
                    &site,
                    zone,
                    "g:i a",
                ));
            }
        })
    });

    let triples = triples();
    group.bench_function("site_health_progress/100-triples", |b| {
        b.iter(|| {
            for &(good, recommended, critical) in &triples {
                black_box(site_health_progress(black_box(good), recommended, critical));
            }
        })
    });

    let responses = responses();
    let formatted = format_events(helpers.as_ref(), &events[..3], &site, "", "g:i a");
    group.bench_function("events_view/4-views", |b| {
        // Each view takes its events by value: the four copies are made outside the timing.
        b.iter_batched(
            || vec![formatted.clone(); responses.len()],
            |copies| {
                for ((response, initiated_by), events) in responses.iter().zip(copies) {
                    black_box(events_view(response, initiated_by, events).to_value());
                }
            },
            BatchSize::SmallInput,
        )
    });

    let (_world, handler, request) = dashboard_setup();
    let sample = get_dashboard(handler.as_ref(), &request);
    println!(
        "in-process GET dashboard: {} widgets, {} plugin widgets, unavailable {:?}",
        count(&sample, "widgets"),
        count(&sample, "pluginWidgets"),
        sample.get("unavailable")
    );
    group.bench_function("get_dashboard/12-widgets", |b| {
        b.iter_batched(
            dashboard_setup,
            // The world is dropped with the answer, after the timing.
            |(world, handler, request)| {
                (black_box(get_dashboard(handler.as_ref(), &request)), world)
            },
            BatchSize::SmallInput,
        )
    });

    group.finish();
    c.final_summary();
}

fn main() {
    // The Dashboard's HTTP stub on both sides, unless the caller names the plugins: set before the sides are spawned,
    // so each inherits it. Without it stock WordPress would call wordpress.org.
    if std::env::var_os("SPEEDYSPEC_BENCH_PLUGINS").is_none() {
        // SAFETY: set at the start of `main`, before any thread is started.
        unsafe { std::env::set_var("SPEEDYSPEC_BENCH_PLUGINS", "dashboard-http-stub") };
    }
    // The in-process group runs once, in the process cargo starts (each stock-vs-runtime side runs in a child of its
    // own, `SPEEDYSPEC_BENCH_SIDE` set), and only under `cargo bench`.
    if std::env::args().any(|arg| arg == "--bench")
        && std::env::var_os("SPEEDYSPEC_BENCH_SIDE").is_none()
        && std::env::var_os("SPEEDYSPEC_BENCH_SKIP_IN_PROCESS").is_none()
    {
        in_process();
    }
    content::main("dashboard routes", &CASES);
}
