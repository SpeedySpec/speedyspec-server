//! The core widgets' data on `GET dashboard` (the reference's `wpAdminGetDashboard.php` widget cases): the Browser and
//! PHP nags, Site Health and its score, At a Glance (counts, comments, the search engines link, the hooks it captures,
//! the version line and the quota), the network Right Now and the Quick Draft, with the ports and helpers as fakes.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_content::HookArg;
use speedyspec_admin_contracts::{AdminReply, CapturedOutput, PageRegistry};
use speedyspec_admin_dashboard::widgets::site_health::site_health_progress;
use speedyspec_admin_dashboard::{DASHBOARD, dashboard_operations, dashboard_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_comments_contracts::CommentCounts;
use speedyspec_wp_dashboard_contracts::{
    BrowserCheck, MetaBoxContext, MetaBoxEntry, PhpCheck, PhpUpdateUrls,
};
use speedyspec_wp_hooks_contracts::HookValue;
use support::fakes::{FakeDashboardSetup, World, call, dashboard_page, s};

/// User 1 on a multisite with the three Dashboards registered and allowed to read them; `dashboard`,
/// `happy-checks`, `comments`, `post-query` and `post-editing` bound.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.multisite.set(true);
    world.identity.allow(&["read", "manage_network", "exist"]);
    for (path, cap) in [
        ("index.php", "read"),
        ("network/index.php", "manage_network"),
        ("user/index.php", "exist"),
    ] {
        world
            .pages
            .register(dashboard_page(path, cap, None))
            .unwrap();
    }
    world.bind(&[
        "dashboard",
        "happy-checks",
        "comments",
        "post-query",
        "post-editing",
    ]);
    *world.editing.posts.borrow_mut() = Some(world.posts.clone());
    Rc::new(world)
}

/// Allows `caps` besides what the Dashboards need.
fn allow(world: &World, caps: &[&str]) {
    let mut all = vec!["read", "manage_network", "exist"];
    all.extend_from_slice(caps);
    world.identity.allow(&all);
}

/// The core widget `id` with its core callback, alone in `normal`.
fn only(world: &World, id: &str, callback: &str) {
    *world.dashboard.contexts.borrow_mut() = Some(Ok(vec![MetaBoxContext {
        context: "normal".to_owned(),
        entries: vec![MetaBoxEntry {
            id: id.to_owned(),
            callback: Some(callback.to_owned()),
        }],
    }]));
}

/// `GET dashboard` with `query` and `headers`, as user 1.
fn request(world: &Rc<World>, query: &[(&str, Value)], headers: &[(&str, &str)]) -> AdminReply {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let handler = dashboard_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == DASHBOARD)
        .expect("the dashboard operation")
        .handler;
    let mut request = call(Value::map(Vec::<(&str, Value)>::new()), query, &[]);
    request.method = RestMethod::Get;
    for (name, value) in headers {
        request
            .headers
            .insert((*name).to_owned(), vec![(*value).to_owned()]);
    }
    let reply = handler.handle(&request).expect("the dashboard");
    assert_eq!(reply.status, 200);
    reply
}

/// The answer.
fn answer(world: &Rc<World>, query: &[(&str, Value)]) -> Value {
    request(world, query, &[]).body
}

/// `widgets[id]`.
fn widget(got: &Value, id: &str) -> Value {
    got.get("widgets")
        .and_then(|w| w.get(id))
        .cloned()
        .unwrap_or_else(|| panic!("no {id} widget: {got:?}"))
}

fn calls(world: &World) -> Vec<String> {
    world.dashboard_calls.borrow().clone()
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn list(items: &[&str]) -> Value {
    Value::List(items.iter().map(|i| s(i)).collect())
}

fn output(html: &str) -> CapturedOutput {
    CapturedOutput {
        html: html.to_owned(),
        error: false,
    }
}

// ---- Browser nag --------------------------------------------------------------------------------------------------

fn browser(is_ie: bool, insecure: bool, img_src: &str, img_src_ssl: &str) -> BrowserCheck {
    BrowserCheck {
        is_ie,
        insecure,
        name: "Acme".to_owned(),
        update_url: "https://acme.test/update".to_owned(),
        img_src: img_src.to_owned(),
        img_src_ssl: img_src_ssl.to_owned(),
    }
}

fn browser_world() -> Rc<World> {
    let world = world();
    only(&world, "dashboard_browser_nag", "wp_dashboard_browser_nag");
    world
}

/// Review Focus 3: the request's User-Agent (empty when absent) reaches the browser check, never a worker default.
#[test]
fn browser_nag_uses_request_user_agent() {
    let world = browser_world();
    *world.happy_checks.browser.borrow_mut() =
        Some(browser(false, false, "http://acme.test/a.png", ""));
    let got = request(&world, &[], &[("user_agent", "Acme/1.0")]).body;
    assert!(
        calls(&world).contains(&"checks.browser:Acme/1.0".to_owned()),
        "{:?}",
        calls(&world)
    );
    assert_eq!(
        widget(&got, "dashboard_browser_nag"),
        Value::map([
            ("message", s("outdated")),
            ("name", s("Acme")),
            ("updateUrl", s("https://acme.test/update")),
            ("image", s("http://acme.test/a.png")),
            ("browseHappyUrl", s("https://browsehappy.com/")),
            ("html", Value::Null),
        ])
    );

    let world = browser_world();
    answer(&world, &[]);
    assert!(calls(&world).contains(&"checks.browser:".to_owned()));
}

/// `ie` before `insecure`; the HTTPS image only over HTTPS and when there is one; no image without `img_src`.
#[test]
fn browser_nag_ie_and_ssl_image() {
    let cases = [
        (
            true,
            true,
            "http://a/i.png",
            "https://a/i.png",
            true,
            "ie",
            s("https://a/i.png"),
        ),
        (
            false,
            true,
            "http://a/i.png",
            "",
            true,
            "insecure",
            s("http://a/i.png"),
        ),
        (
            false,
            false,
            "http://a/i.png",
            "https://a/i.png",
            false,
            "outdated",
            s("http://a/i.png"),
        ),
        (
            false,
            false,
            "",
            "https://a/i.png",
            true,
            "outdated",
            Value::Null,
        ),
    ];
    for (is_ie, insecure, src, ssl_src, ssl, message, image) in cases {
        let world = browser_world();
        world.helpers.ssl.set(ssl);
        *world.happy_checks.browser.borrow_mut() = Some(browser(is_ie, insecure, src, ssl_src));
        let got = widget(&answer(&world, &[]), "dashboard_browser_nag");
        assert_eq!(got.get("message"), Some(&s(message)), "{got:?}");
        assert_eq!(got.get("image"), Some(&image), "{got:?}");
    }
}

/// Browse Happy in the user's locale, unless it is `en_US`; no browser data, no message and no link.
#[test]
fn browser_nag_locale_query() {
    let world = browser_world();
    *world.helpers.locale.borrow_mut() = Some("fr_FR".to_owned());
    *world.happy_checks.browser.borrow_mut() = Some(browser(false, false, "", ""));
    let got = widget(&answer(&world, &[]), "dashboard_browser_nag");
    assert_eq!(
        got.get("browseHappyUrl"),
        Some(&s("https://browsehappy.com/?locale=fr_FR"))
    );

    let world = browser_world();
    let got = widget(&answer(&world, &[]), "dashboard_browser_nag");
    assert_eq!(
        got,
        Value::map([
            ("message", Value::Null),
            ("name", s("")),
            ("updateUrl", s("")),
            ("image", Value::Null),
            ("browseHappyUrl", s("")),
            ("html", Value::Null),
        ])
    );
}

/// The classic nag's HTML only when `browse-happy-notice` has a callback; a nag that failed prints nothing.
#[test]
fn browser_nag_html_only_when_hooked() {
    let world = browser_world();
    *world.dashboard.classic_html.borrow_mut() = Some(Ok("<div>nag</div>".to_owned()));
    let got = widget(&answer(&world, &[]), "dashboard_browser_nag");
    assert_eq!(got.get("html"), Some(&Value::Null));
    assert!(
        !calls(&world)
            .iter()
            .any(|c| c.starts_with("setup.classic_html"))
    );

    let world = browser_world();
    world.helpers.hook(&["browse-happy-notice"]);
    *world.dashboard.classic_html.borrow_mut() = Some(Ok("<div>nag</div>".to_owned()));
    let got = widget(&answer(&world, &[]), "dashboard_browser_nag");
    assert_eq!(got.get("html"), Some(&s("<div>nag</div>")));
    assert!(calls(&world).contains(&"setup.classic_html:BrowserNag".to_owned()));

    let world = browser_world();
    world.helpers.hook(&["browse-happy-notice"]);
    *world.dashboard.classic_html.borrow_mut() = Some(Err(FakeDashboardSetup::failure("nag")));
    let got = widget(&answer(&world, &[]), "dashboard_browser_nag");
    assert_eq!(got.get("html"), Some(&s("")));
}

/// No happy checks bound: both nags are failed widgets, and `dashboard` is listed (D7).
#[test]
fn nags_unbound_unavailable() {
    let world = world();
    world.unbind("happy-checks");
    *world.dashboard.contexts.borrow_mut() = Some(Ok(vec![MetaBoxContext {
        context: "normal".to_owned(),
        entries: vec![
            MetaBoxEntry {
                id: "dashboard_browser_nag".to_owned(),
                callback: Some("wp_dashboard_browser_nag".to_owned()),
            },
            MetaBoxEntry {
                id: "dashboard_php_nag".to_owned(),
                callback: Some("wp_dashboard_php_nag".to_owned()),
            },
        ],
    }]));
    let got = answer(&world, &[]);
    assert_eq!(
        keys(got.get("pluginWidgets").unwrap()),
        ["dashboard_browser_nag", "dashboard_php_nag"]
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["dashboard"])));
}

// ---- PHP nag ------------------------------------------------------------------------------------------------------

fn php_world(check: Option<PhpCheck>, urls: PhpUpdateUrls) -> Rc<World> {
    let world = world();
    only(&world, "dashboard_php_nag", "wp_dashboard_php_nag");
    *world.happy_checks.php.borrow_mut() = check;
    *world.happy_checks.urls.borrow_mut() = Some(urls);
    world
}

fn urls(annotation: &str, direct: &str) -> PhpUpdateUrls {
    PhpUpdateUrls {
        update_url: "https://wordpress.org/support/update-php/".to_owned(),
        annotation: annotation.to_owned(),
        default_url: "https://wordpress.org/support/update-php/#default".to_owned(),
        direct_url: direct.to_owned(),
        php_version: "7.4.33".to_owned(),
    }
}

fn check(is_secure: Option<bool>, future: bool, recommended: &str) -> PhpCheck {
    PhpCheck {
        is_secure,
        is_lower_than_future_minimum: future,
        recommended_version: recommended.to_owned(),
    }
}

/// Without PHP version data the message is `null` but the URLs are answered; a check that does not know whether the
/// version is secure reads as secure.
#[test]
fn php_nag_secure_none_message_null() {
    let world = php_world(None, urls("", ""));
    let got = widget(&answer(&world, &[]), "dashboard_php_nag");
    assert_eq!(
        got,
        Value::map([
            ("message", Value::Null),
            ("phpVersion", s("7.4.33")),
            ("recommendedVersion", Value::Null),
            ("updateUrl", s("https://wordpress.org/support/update-php/")),
            ("defaultUpdateUrl", Value::Null),
            ("directUpdateUrl", Value::Null),
        ])
    );
    // The check first, then the URLs, as the reference.
    let calls = calls(&world);
    let at = |c: &str| calls.iter().position(|x| x == c).unwrap();
    assert!(at("checks.php") < at("checks.php_update_urls"));

    let world = php_world(Some(check(None, false, "8.3")), urls("", ""));
    let got = widget(&answer(&world, &[]), "dashboard_php_nag");
    assert_eq!(got.get("message"), Some(&s("outdated")));
    assert_eq!(got.get("recommendedVersion"), Some(&s("8.3")));
}

/// `insecure-future`, `insecure`, `future` and `outdated`.
#[test]
fn php_nag_insecure_future() {
    for (secure, future, message) in [
        (Some(false), true, "insecure-future"),
        (Some(false), false, "insecure"),
        (Some(true), true, "future"),
        (Some(true), false, "outdated"),
    ] {
        let world = php_world(Some(check(secure, future, "")), urls("", ""));
        let got = widget(&answer(&world, &[]), "dashboard_php_nag");
        assert_eq!(got.get("message"), Some(&s(message)), "{secure:?} {future}");
        assert_eq!(got.get("recommendedVersion"), Some(&Value::Null));
    }
}

/// The default URL only when the host changed the URL (an annotation is shown); the host's direct URL when set.
#[test]
fn php_nag_default_url_needs_annotation() {
    let world = php_world(
        Some(check(Some(true), false, "8.3")),
        urls(
            "This resource is provided by your host.",
            "https://host.test/php",
        ),
    );
    let got = widget(&answer(&world, &[]), "dashboard_php_nag");
    assert_eq!(
        got.get("defaultUpdateUrl"),
        Some(&s("https://wordpress.org/support/update-php/#default"))
    );
    assert_eq!(
        got.get("directUpdateUrl"),
        Some(&s("https://host.test/php"))
    );
}

// ---- Site Health --------------------------------------------------------------------------------------------------

/// `wp_admin_site_health_progress()`: no test counted, no score; otherwise `100 − ceil(failed / total · 100)`.
#[test]
fn site_health_progress_cases() {
    let pi180 = std::f64::consts::PI * 180.0;
    assert_eq!(site_health_progress(0, 0, 0), (None, "loading"));
    for (good, recommended, critical, score, status) in [
        (10, 0, 0, 100, "good"),
        // The brief's 92 is a slip: failed 1 of 12 is 8.33, ceil 9, so 91.
        (10, 2, 0, 91, "good"),
        (
            5,
            0,
            1,
            100 - (1.5f64 / 6.5 * 100.0).ceil() as i64,
            "improvable",
        ),
        (0, 0, 3, 0, "improvable"),
        (1, 1, 0, 75, "improvable"),
    ] {
        let (progress, label) = site_health_progress(good, recommended, critical);
        let progress = progress.expect("a score");
        assert_eq!(progress.score, score, "{good} {recommended} {critical}");
        assert_eq!(progress.status, status);
        assert_eq!(label, status);
        let offset = ((100 - score) as f64 / 100.0) * pi180;
        assert_eq!(progress.dash_offset, offset);
    }
    assert_eq!(site_health_progress(5, 0, 1).0.unwrap().score, 76);
    assert_eq!(site_health_progress(10, 0, 0).0.unwrap().dash_offset, 0.0);
}

fn health_world(transient: Option<&str>) -> Rc<World> {
    let world = world();
    only(&world, "dashboard_site_health", "wp_dashboard_site_health");
    if let Some(json) = transient {
        world
            .helpers
            .transients
            .borrow_mut()
            .insert("health-check-site-status-result".to_owned(), s(json));
    }
    world
}

/// Each message, and the singular and plural "Take a look at …".
#[test]
fn site_health_messages() {
    let text = |n: i64, unit: &str| {
        format!(
            "Take a look at the <strong>{n} {unit}</strong> on the <a href=\"site-health.php\">Site Health screen</a>."
        )
    };
    for (json, message, issues, issues_text) in [
        (
            r#"{"good":5,"recommended":0,"critical":0}"#,
            "all-clear",
            0,
            Value::Null,
        ),
        (
            r#"{"good":5,"recommended":0,"critical":1}"#,
            "critical-one",
            1,
            s(&text(1, "item")),
        ),
        (
            r#"{"good":5,"recommended":1,"critical":2}"#,
            "critical-many",
            3,
            s(&text(3, "items")),
        ),
        (
            r#"{"good":5,"recommended":1,"critical":0}"#,
            "recommended-one",
            1,
            s(&text(1, "item")),
        ),
        (
            r#"{"good":"5","recommended":"4"}"#,
            "recommended-many",
            4,
            s(&text(4, "items")),
        ),
    ] {
        let world = health_world(Some(json));
        let got = widget(&answer(&world, &[]), "dashboard_site_health");
        assert_eq!(
            keys(&got),
            [
                "hasResults",
                "counts",
                "issues",
                "message",
                "issuesText",
                "label",
                "progress",
                "url"
            ]
        );
        assert_eq!(got.get("hasResults"), Some(&Value::Bool(true)), "{json}");
        assert_eq!(got.get("message"), Some(&s(message)), "{json}");
        assert_eq!(got.get("issues"), Some(&Value::Int(issues)), "{json}");
        assert_eq!(got.get("issuesText"), Some(&issues_text), "{json}");
        assert_eq!(got.get("url"), Some(&s("site-health.php")));
    }
    let world = health_world(Some(r#"{"good":10,"recommended":2,"critical":0}"#));
    let got = widget(&answer(&world, &[]), "dashboard_site_health");
    assert_eq!(
        got.get("counts"),
        Some(&Value::map([
            ("good", Value::Int(10)),
            ("recommended", Value::Int(2)),
            ("critical", Value::Int(0)),
        ]))
    );
    assert_eq!(got.get("label"), Some(&s("good")));
    assert_eq!(
        got.get("progress"),
        Some(&Value::map([
            ("score", Value::Int(91)),
            ("status", s("good")),
            (
                "dashOffset",
                Value::Float((9.0 / 100.0) * (std::f64::consts::PI * 180.0))
            ),
        ]))
    );
}

/// No stored results: `no-results`, no score, `no-information`; stored results that are not JSON count nothing
/// (`all-clear`, `loading`).
#[test]
fn site_health_no_transient_no_information() {
    let world = health_world(None);
    let got = widget(&answer(&world, &[]), "dashboard_site_health");
    assert_eq!(got.get("hasResults"), Some(&Value::Bool(false)));
    assert_eq!(got.get("message"), Some(&s("no-results")));
    assert_eq!(got.get("issues"), Some(&Value::Int(0)));
    assert_eq!(got.get("issuesText"), Some(&Value::Null));
    assert_eq!(got.get("label"), Some(&s("no-information")));
    assert_eq!(got.get("progress"), Some(&Value::Null));

    let world = health_world(Some("not json"));
    let got = widget(&answer(&world, &[]), "dashboard_site_health");
    assert_eq!(got.get("hasResults"), Some(&Value::Bool(true)));
    assert_eq!(got.get("message"), Some(&s("all-clear")));
    assert_eq!(got.get("label"), Some(&s("loading")));
}

// ---- At a Glance --------------------------------------------------------------------------------------------------

fn counted(publish: &str) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".to_owned(),
        properties: vec![
            (
                speedyspec_php_serialize::PhpKey::Str(b"publish".to_vec()),
                PhpValue::Str(publish.as_bytes().to_vec()),
            ),
            (
                speedyspec_php_serialize::PhpKey::Str(b"draft".to_vec()),
                PhpValue::Str(b"2".to_vec()),
            ),
        ],
    }
}

fn glance_world() -> Rc<World> {
    let world = world();
    only(&world, "dashboard_right_now", "wp_dashboard_right_now");
    world
        .options
        .values
        .borrow_mut()
        .insert("blog_public".to_owned(), HookValue::Str("1".to_owned()));
    world
}

/// The published posts and pages, each linked only for a user who may edit them; the default version line.
#[test]
fn glance_counts_and_caps() {
    let world = glance_world();
    allow(&world, &["edit_posts"]);
    world
        .posts
        .counts
        .borrow_mut()
        .insert("post".to_owned(), counted("3"));
    world
        .posts
        .counts
        .borrow_mut()
        .insert("page".to_owned(), counted("1234"));
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(
        keys(&got),
        [
            "counts",
            "comments",
            "glanceItems",
            "version",
            "searchEngines",
            "quota",
            "actions"
        ]
    );
    assert_eq!(
        got.get("counts"),
        Some(&Value::List(vec![
            Value::map([
                ("type", s("post")),
                ("text", s("3 Published posts")),
                ("url", s("edit.php?post_status=publish&post_type=post")),
            ]),
            Value::map([
                ("type", s("page")),
                ("text", s("1,234 Published pages")),
                ("url", Value::Null),
            ]),
        ]))
    );
    assert_eq!(
        got.get("version"),
        Some(&Value::map([
            ("version", s("7.3")),
            ("theme", s("Twenty Twenty-Six")),
            ("themesUrl", Value::Null),
            ("text", Value::Null),
            ("update", Value::Null),
        ]))
    );
    for key in [
        "comments",
        "glanceItems",
        "searchEngines",
        "quota",
        "actions",
    ] {
        assert_eq!(got.get(key), Some(&Value::Null), "{key}");
    }

    // One published post; none published is no row.
    let world = glance_world();
    allow(&world, &["edit_posts", "switch_themes", "update_core"]);
    world
        .posts
        .counts
        .borrow_mut()
        .insert("post".to_owned(), counted("1"));
    world
        .posts
        .counts
        .borrow_mut()
        .insert("page".to_owned(), counted("0"));
    *world.helpers.core_update.borrow_mut() = Some(Value::map([
        ("response", s("upgrade")),
        ("current", s("7.4")),
    ]));
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(
        got.get("counts").map(|c| match c {
            Value::List(items) => items.len(),
            _ => 0,
        }),
        Some(1)
    );
    assert_eq!(
        got.get("counts").and_then(|c| match c {
            Value::List(items) => items[0].get("text").cloned(),
            _ => None,
        }),
        Some(s("1 Published post"))
    );
    let version = got.get("version").unwrap();
    assert_eq!(version.get("themesUrl"), Some(&s("themes.php")));
    assert_eq!(
        version.get("update"),
        Some(&Value::map([
            ("text", s("Update to 7.4")),
            ("url", s("network/update-core.php")),
        ]))
    );
}

/// "Search engines discouraged" on the site Dashboard for a user who manages options, while the site is not public.
#[test]
fn glance_search_engines_discouraged() {
    let world = glance_world();
    allow(&world, &["manage_options"]);
    world
        .options
        .values
        .borrow_mut()
        .insert("blog_public".to_owned(), HookValue::Str("0".to_owned()));
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(
        got.get("searchEngines"),
        Some(&Value::map([
            ("title", s("")),
            ("text", s("Search engines discouraged")),
            ("url", s("options-reading.php")),
        ]))
    );
    let fired = world.fired();
    let at = |h: &str| fired.iter().position(|x| x == h).unwrap();
    assert!(at("privacy_on_link_title") < at("privacy_on_link_text"));

    // A public site, or a user who may not manage options: no link, no filter.
    let world = glance_world();
    allow(&world, &["manage_options"]);
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(got.get("searchEngines"), Some(&Value::Null));
    let world = glance_world();
    world.options.values.borrow_mut().clear();
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(got.get("searchEngines"), Some(&Value::Null));
    assert!(!world.fired().contains(&"privacy_on_link_title".to_owned()));
}

/// The hooks At a Glance fires, in the reference's order: `dashboard_glance_items`, the search engines filters, the
/// captured `rightnow_end` and `activity_box_end` (core's quota callback skipped), `update_right_now_text`; then
/// the quota, when core's callback is on `activity_box_end`.
#[test]
fn glance_filters_fire_in_order() {
    let world = glance_world();
    allow(&world, &["manage_options", "switch_themes", "upload_files"]);
    world
        .options
        .values
        .borrow_mut()
        .insert("blog_public".to_owned(), HookValue::Str("0".to_owned()));
    world.helpers.callbacks.borrow_mut().extend([
        ("rightnow_end".to_owned(), vec!["acme_rightnow".to_owned()]),
        (
            "activity_box_end".to_owned(),
            vec!["wp_dashboard_quota".to_owned()],
        ),
        (
            "update_right_now_text".to_owned(),
            vec!["acme_version".to_owned()],
        ),
    ]);
    world.classic.actions.borrow_mut().extend([
        (
            "rightnow_end".to_owned(),
            vec![output("<p>a</p>"), output("<p>b</p>")],
        ),
        ("activity_box_end".to_owned(), vec![output("<p>c</p>")]),
    ]);
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook: &str, _: &[Value]| match hook {
        "dashboard_glance_items" => Some(Value::List(vec![s("<li>5 Books</li>"), Value::Int(7)])),
        "update_right_now_text" => Some(s("WP %1$s with %2$s.")),
        _ => None,
    }));
    *world.helpers.quota.borrow_mut() = Some((100.0, 75.5));
    let got = widget(&answer(&world, &[]), "dashboard_right_now");

    let fired: Vec<String> = world
        .fired()
        .into_iter()
        .filter(|h| {
            [
                "dashboard_glance_items",
                "privacy_on_link_title",
                "privacy_on_link_text",
                "update_right_now_text",
            ]
            .contains(&h.as_str())
        })
        .collect();
    assert_eq!(
        fired,
        [
            "dashboard_glance_items",
            "privacy_on_link_title",
            "privacy_on_link_text",
            "update_right_now_text"
        ]
    );
    let captures: Vec<String> = calls(&world)
        .into_iter()
        .filter(|c| c.starts_with("classic.capture_action"))
        .collect();
    assert_eq!(
        captures,
        [
            "classic.capture_action:rightnow_end-wp_dashboard_quota",
            "classic.capture_action:activity_box_end-wp_dashboard_quota"
        ]
    );
    assert_eq!(
        got.get("glanceItems"),
        Some(&list(&["<li>5 Books</li>", "7"]))
    );
    assert_eq!(got.get("actions"), Some(&s("<p>a</p><p>b</p><p>c</p>")));
    assert_eq!(
        got.get("version").and_then(|v| v.get("text")),
        Some(&s(
            "WP 7.3 with <a href=\"themes.php\">Twenty Twenty-Six</a>."
        ))
    );
    assert_eq!(
        got.get("quota"),
        Some(&Value::map([
            ("allowed", Value::map([("text", s("100 MB Space Allowed"))])),
            (
                "used",
                Value::map([
                    ("text", s("75.50 MB (76%) Space Used")),
                    ("warning", Value::Bool(true)),
                ]),
            ),
            ("url", s("upload.php")),
        ]))
    );

    // Only core's quota callback hooked: nothing captured.
    let world = glance_world();
    world.helpers.callbacks.borrow_mut().insert(
        "activity_box_end".to_owned(),
        vec!["wp_dashboard_quota".to_owned()],
    );
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(got.get("actions"), Some(&Value::Null));
    // The user may not upload files: no quota.
    assert_eq!(got.get("quota"), Some(&Value::Null));
    assert!(
        !calls(&world)
            .iter()
            .any(|c| c.starts_with("classic.capture_action"))
    );
}

/// The comment counts come from the comments area; unbound, they are `null` and `comments` is listed.
#[test]
fn glance_comments_unbound_unavailable() {
    let world = glance_world();
    *world.comments.counts.borrow_mut() = CommentCounts {
        approved: 2,
        moderated: 0,
        ..CommentCounts::default()
    };
    let got = answer(&world, &[]);
    assert_eq!(
        widget(&got, "dashboard_right_now").get("comments"),
        Some(&Value::map([
            (
                "approved",
                Value::map([("text", s("2 Comments")), ("url", s("edit-comments.php"))]),
            ),
            (
                "moderated",
                Value::map([
                    ("text", s("0 Comments in moderation")),
                    ("url", s("edit-comments.php?comment_status=moderated")),
                    ("hidden", Value::Bool(true)),
                ]),
            ),
        ]))
    );
    assert!(got.get("unavailable").is_none());

    let world = glance_world();
    world.unbind("comments");
    let got = answer(&world, &[]);
    assert_eq!(
        widget(&got, "dashboard_right_now").get("comments"),
        Some(&Value::Null)
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["comments"])));

    // Posts unbound: the widget fails, `posts` listed.
    let world = glance_world();
    let mut world = Rc::try_unwrap(world).ok().expect("one owner");
    world.posts_unbound = true;
    let world = Rc::new(world);
    let got = answer(&world, &[]);
    assert!(
        got.get("pluginWidgets")
            .and_then(|p| p.get("dashboard_right_now"))
            .is_some()
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["posts"])));
}

// ---- Network Right Now --------------------------------------------------------------------------------------------

/// The links for the users who may use them, the counts sentence, the search screens and the captured actions.
#[test]
fn network_right_now_caps_and_text() {
    let world = world();
    only(
        &world,
        "network_dashboard_right_now",
        "wp_network_dashboard_right_now",
    );
    allow(&world, &["create_sites"]);
    world.helpers.network_counts.set((2, 1));
    let got = widget(
        &answer(&world, &[("context", s("network"))]),
        "network_dashboard_right_now",
    );
    assert_eq!(
        got,
        Value::map([
            (
                "actions",
                Value::List(vec![Value::map([
                    ("key", s("create-site")),
                    ("text", s("Create a New Site")),
                    ("url", s("network/site-new.php")),
                ])]),
            ),
            ("text", s("You have 1 site and 2 users.")),
            (
                "search",
                Value::map([
                    ("users", s("network/users.php")),
                    ("sites", s("network/sites.php")),
                ]),
            ),
            ("resultHtml", Value::Null),
            ("endHtml", Value::Null),
        ])
    );

    let world = crate::world();
    only(
        &world,
        "network_dashboard_right_now",
        "wp_network_dashboard_right_now",
    );
    allow(&world, &["create_sites", "create_users"]);
    world.helpers.network_counts.set((1, 1234));
    world
        .helpers
        .hook(&["wpmuadminresult", "mu_activity_box_end"]);
    world.classic.actions.borrow_mut().extend([
        ("wpmuadminresult".to_owned(), vec![output("<p>r</p>")]),
        ("mu_rightnow_end".to_owned(), vec![output("<p>e</p>")]),
        ("mu_activity_box_end".to_owned(), vec![output("<p>f</p>")]),
    ]);
    let got = widget(
        &answer(&world, &[("context", s("network"))]),
        "network_dashboard_right_now",
    );
    assert_eq!(
        got.get("actions").map(|a| match a {
            Value::List(items) => items.iter().map(|i| i.get("key").cloned()).collect(),
            _ => Vec::new(),
        }),
        Some(vec![Some(s("create-site")), Some(s("create-user"))])
    );
    assert_eq!(
        got.get("text"),
        Some(&s("You have 1,234 sites and 1 user."))
    );
    assert_eq!(got.get("resultHtml"), Some(&s("<p>r</p>")));
    assert_eq!(got.get("endHtml"), Some(&s("<p>e</p><p>f</p>")));
}

// ---- Quick Draft --------------------------------------------------------------------------------------------------

fn quick_world() -> Rc<World> {
    let world = world();
    only(&world, "dashboard_quick_press", "wp_dashboard_quick_press");
    allow(&world, &["edit_posts"]);
    world
}

/// The auto-draft is created once and kept in the user option; the next Dashboard reuses it.
#[test]
fn quick_press_creates_auto_draft_once() {
    let world = quick_world();
    let got = widget(&answer(&world, &[]), "dashboard_quick_press");
    assert_eq!(
        got,
        Value::map([
            ("canEdit", Value::Bool(true)),
            ("postId", Value::Int(100)),
            ("titleLabel", s("Title")),
            (
                "drafts",
                Value::map([("items", Value::List(Vec::new())), ("viewAll", Value::Null)]),
            ),
        ])
    );
    let got = widget(&answer(&world, &[]), "dashboard_quick_press");
    assert_eq!(got.get("postId"), Some(&Value::Int(100)));
    assert_eq!(world.editing.defaults.borrow().len(), 1);
    assert_eq!(world.helpers.updated_user_options.borrow().len(), 1);
    // `enter_title_here` before the drafts' query filter.
    let fired = world.fired();
    let at = |h: &str| fired.iter().position(|x| x == h).unwrap();
    assert!(at("enter_title_here") < at("dashboard_recent_drafts_query_args"));
}

/// A user who may not edit posts gets `{canEdit: false}`, and no auto-draft is made.
#[test]
fn quick_press_subscriber_can_edit_false() {
    let world = world();
    only(&world, "dashboard_quick_press", "wp_dashboard_quick_press");
    let got = widget(&answer(&world, &[]), "dashboard_quick_press");
    assert_eq!(got, Value::map([("canEdit", Value::Bool(false))]));
    assert!(world.editing.defaults.borrow().is_empty());

    // The post editing area unbound: a failed widget, `post-editing` listed, nothing made.
    let world = quick_world();
    world.unbind("post-editing");
    let got = answer(&world, &[]);
    assert!(
        got.get("pluginWidgets")
            .and_then(|p| p.get("dashboard_quick_press"))
            .is_some()
    );
    assert_eq!(got.get("unavailable"), Some(&list(&["post-editing"])));
    assert!(world.editing.defaults.borrow().is_empty());
}

/// `enter_title_here` gets the title and the auto-draft as a post object; its answer is kept to the inline markup.
#[test]
fn quick_press_title_label_filter_gets_post() {
    let world = quick_world();
    *world.helpers.respond.borrow_mut() = Some(Rc::new(|hook: &str| {
        (hook == "enter_title_here").then(|| Ok(s("<em>Headline</em>")))
    }));
    let got = widget(&answer(&world, &[]), "dashboard_quick_press");
    assert_eq!(got.get("titleLabel"), Some(&s("<em>Headline</em>")));
    let applied = world.helpers.applied.borrow();
    let (_, args) = applied
        .iter()
        .find(|(hook, _)| hook == "enter_title_here")
        .expect("enter_title_here");
    assert_eq!(args, &[HookArg::Value(s("Title")), HookArg::Post(100)]);
}

// ---- Fix round 1 --------------------------------------------------------------------------------------------------

/// At a Glance with `update_right_now_text` hooked, answering `format`; the user may not switch themes.
fn version_text(format: &'static str) -> (Rc<World>, Value) {
    let world = glance_world();
    world.helpers.callbacks.borrow_mut().insert(
        "update_right_now_text".to_owned(),
        vec!["acme_version".to_owned()],
    );
    *world.hooks.respond.borrow_mut() = Some(Rc::new(move |hook: &str, _: &[Value]| {
        (hook == "update_right_now_text").then(|| s(format))
    }));
    let got = answer(&world, &[]);
    (world, got)
}

/// I1: the filtered line is formatted by PHP's `sprintf()`: `%1$d` of `7.3` is 7, width and precision apply.
#[test]
fn glance_version_text_uses_php_sprintf() {
    let (_, got) = version_text("v%1$d [%2$5.3s] %%");
    assert_eq!(
        widget(&got, "dashboard_right_now")
            .get("version")
            .and_then(|v| v.get("text")),
        Some(&s("v7 [  Twe] %"))
    );
}

/// I1: a format PHP's `sprintf()` throws on (a missing argument, an unknown conversion) fails the widget.
#[test]
fn glance_version_text_sprintf_throw_fails_widget() {
    for format in ["%1$s %3$s", "WordPress %1$s %y"] {
        let (_, got) = version_text(format);
        assert!(
            got.get("pluginWidgets")
                .and_then(|p| p.get("dashboard_right_now"))
                .is_some(),
            "{format}: {got:?}"
        );
        assert!(
            got.get("widgets")
                .and_then(|w| w.get("dashboard_right_now"))
                .is_none()
        );
    }
}

/// M1: `wp_get_theme()` once, before the capability check; for a user who may not switch themes the name is cast
/// after the filter and `get_bloginfo()`, then read plain from the same object.
#[test]
fn glance_theme_loaded_once_in_order() {
    let (world, _) = version_text("%1$s %2$s");
    let fired = world.fired();
    let at = |h: &str| {
        fired
            .iter()
            .position(|x| x == h)
            .unwrap_or_else(|| panic!("{h}: {fired:?}"))
    };
    assert_eq!(fired.iter().filter(|h| *h == "wp_get_theme").count(), 1);
    assert!(at("wp_get_theme") < at("update_right_now_text"));
    assert!(at("update_right_now_text") < at("get_bloginfo:version"));
    assert!(at("get_bloginfo:version") < at("theme_name:true"));
    assert!(at("theme_name:true") < at("theme_name:false"));

    // A user who may switch themes: the link is built before the filter.
    let world = glance_world();
    allow(&world, &["switch_themes"]);
    world.helpers.hook(&["update_right_now_text"]);
    answer(&world, &[]);
    let fired = world.fired();
    let at = |h: &str| fired.iter().position(|x| x == h).unwrap();
    assert_eq!(fired.iter().filter(|h| *h == "wp_get_theme").count(), 1);
    assert!(at("theme_name:true") < at("update_right_now_text"));
}

/// M3: stored results a filter made an array: PHP's `json_decode()` throws a `TypeError`, so the widget fails.
#[test]
fn site_health_array_transient_fails() {
    let world = health_world(None);
    world.helpers.transients.borrow_mut().insert(
        "health-check-site-status-result".to_owned(),
        Value::map([("good", Value::Int(3))]),
    );
    let got = answer(&world, &[]);
    assert!(
        got.get("pluginWidgets")
            .and_then(|p| p.get("dashboard_site_health"))
            .is_some(),
        "{got:?}"
    );
}

/// M4: the percentage rounds half away from zero, as PHP's `number_format()` does (74.5 is 75, not 74).
#[test]
fn glance_quota_rounds_half_away() {
    let world = glance_world();
    allow(&world, &["upload_files"]);
    world.helpers.callbacks.borrow_mut().insert(
        "activity_box_end".to_owned(),
        vec!["wp_dashboard_quota".to_owned()],
    );
    *world.helpers.quota.borrow_mut() = Some((100.0, 74.5));
    let got = widget(&answer(&world, &[]), "dashboard_right_now");
    assert_eq!(
        got.get("quota")
            .and_then(|q| q.get("used"))
            .and_then(|u| u.get("text")),
        Some(&s("74.50 MB (75%) Space Used"))
    );
}
