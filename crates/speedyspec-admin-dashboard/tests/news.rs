//! `GET dashboard/news`: the reference's `test_news_feeds_are_listed_and_cached` and
//! `test_news_feed_errors_and_filters`, with the feeds, the hooks and the transients as fakes; the feed's key order,
//! the cache key, the items' links and titles, and the route with its area unbound or signed out.

mod support;

use std::rc::Rc;

use md5::{Digest, Md5};
use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{
    AdminError, AdminReply, PageRegistry, RouteHandler, RouteRegistry,
};
use speedyspec_admin_dashboard::{NEWS, dashboard_operations, dashboard_registrar};
use speedyspec_admin_shell::ShellFailure;
use speedyspec_operation_contracts::Value;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_dashboard_contracts::{FeedError, FeedItem, FeedItems};
use support::fakes::{World, call, dashboard_page, s};

const NEWS_FEED: &str = "https://wordpress.org/news/feed/";
const PLANET_FEED: &str = "https://planet.wordpress.org/feed/";

/// The seven filters, in the reference's order.
const FILTERS: [&str; 7] = [
    "dashboard_primary_link",
    "dashboard_primary_feed",
    "dashboard_primary_title",
    "dashboard_secondary_link",
    "dashboard_secondary_feed",
    "dashboard_secondary_title",
    "dashboard_secondary_items",
];

/// A signed-in site with the Dashboard registered (`read`), the user allowed to read it and the feeds bound.
fn world() -> Rc<World> {
    let world = World::with_types();
    world.identity.allow(&["read"]);
    world
        .pages
        .register(dashboard_page("index.php", "read", None))
        .unwrap();
    world.bind(&["feeds"]);
    Rc::new(world)
}

/// A feed of `n` items, `{prefix} &amp; post {i}` linking to `https://example.org/{prefix}/{i}`.
fn feed(prefix: &str, n: u64) -> FeedItems {
    FeedItems {
        quantity: n,
        items: (1..=n)
            .map(|i| FeedItem {
                title: format!("{prefix} &amp; post {i}"),
                link: format!("https://example.org/{prefix}/{i}"),
            })
            .collect(),
    }
}

fn answer(world: &World, url: &str, feed: Result<FeedItems, FeedError>) {
    world
        .feeds
        .answers
        .borrow_mut()
        .insert(url.to_owned(), feed);
}

/// `GET dashboard/news`, as `user`.
fn run(world: &Rc<World>, user: Option<u64>) -> Result<AdminReply, AdminError> {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let route = routes
        .routes()
        .into_iter()
        .find(|r| r.name.as_str() == NEWS)
        .expect("the news route");
    assert_eq!(route.methods, [RestMethod::Get]);
    assert!(matches!(route.handler, RouteHandler::Operation(_)));
    assert_eq!(route.hooks, FILTERS);
    let handler = dashboard_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == NEWS)
        .expect("the news operation")
        .handler;
    let mut request = call(Value::map(Vec::<(&str, Value)>::new()), &[], &[]);
    request.method = RestMethod::Get;
    request.user = user;
    handler.handle(&request)
}

/// The news, as user 1.
fn news(world: &Rc<World>) -> Value {
    let reply = run(world, Some(1)).expect("the news");
    assert_eq!(reply.status, 200);
    reply.body
}

fn feeds(news: &Value) -> Vec<Value> {
    match news.get("feeds") {
        Some(Value::List(feeds)) => feeds.clone(),
        other => panic!("{other:?}"),
    }
}

fn items(feed: &Value) -> Vec<Value> {
    match feed.get("items") {
        Some(Value::List(items)) => items.clone(),
        other => panic!("{other:?}"),
    }
}

fn item(title: &str, url: &str) -> Value {
    Value::map([("title", s(title)), ("url", s(url))])
}

fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn key(locale: &str) -> String {
    format!(
        "dash_v2_feeds_{}",
        md5_hex(&format!("dashboard_primary_{locale}"))
    )
}

#[test]
fn news_lists_both_feeds() {
    let world = world();
    answer(&world, NEWS_FEED, Ok(feed("news", 4)));
    answer(&world, PLANET_FEED, Ok(feed("planet", 5)));

    let news = news(&world);
    let feeds = feeds(&news);

    assert_eq!(
        feeds
            .iter()
            .map(|f| f.get("type").cloned())
            .collect::<Vec<_>>(),
        [Some(s("news")), Some(s("planet"))]
    );
    assert_eq!(
        feeds[0].get("link"),
        Some(&s("https://wordpress.org/news/"))
    );
    assert_eq!(feeds[0].get("title"), Some(&s("WordPress Blog")));
    assert_eq!(
        items(&feeds[0]),
        [
            item("news & post 1", "https://example.org/news/1"),
            item("news & post 2", "https://example.org/news/2"),
        ]
    );
    assert_eq!(
        feeds[1].get("link"),
        Some(&s("https://planet.wordpress.org/"))
    );
    assert_eq!(feeds[1].get("title"), Some(&s("Other WordPress News")));
    assert_eq!(items(&feeds[1]).len(), 3);
    assert_eq!(feeds[1].get("error"), Some(&Value::Null));
    assert_eq!(feeds[1].get("empty"), Some(&Value::Bool(false)));
    assert_eq!(
        *world.feeds.asked.borrow(),
        [(NEWS_FEED.to_owned(), 2), (PLANET_FEED.to_owned(), 3)]
    );

    // Kept twelve hours, then answered from the cache.
    assert_eq!(
        *world.helpers.set_transients.borrow(),
        [(key("en_US"), news.clone(), 43200)]
    );
    world.feeds.asked.borrow_mut().clear();
    assert_eq!(self::news(&world), news);
    assert!(world.feeds.asked.borrow().is_empty(), "cached");
}

/// Each feed's keys, in the reference's order (Review Focus 2); the answer's own key.
#[test]
fn news_feed_key_order() {
    let world = world();
    let news = news(&world);
    let Value::Map(top) = &news else {
        panic!("{news:?}")
    };
    assert_eq!(
        top.keys().map(String::as_str).collect::<Vec<_>>(),
        ["feeds"]
    );
    for feed in feeds(&news) {
        let Value::Map(map) = &feed else {
            panic!("{feed:?}")
        };
        assert_eq!(
            map.keys().map(String::as_str).collect::<Vec<_>>(),
            ["type", "link", "title", "items", "error", "empty"]
        );
        // Every feed is empty by default.
        assert_eq!(feed.get("empty"), Some(&Value::Bool(true)));
        assert_eq!(feed.get("items"), Some(&Value::List(Vec::new())));
        assert_eq!(feed.get("error"), Some(&Value::Null));
    }
}

#[test]
fn news_cache_key() {
    let world = world();
    *world.helpers.locale.borrow_mut() = Some("de_DE".to_owned());
    news(&world);
    let expected = key("de_DE");
    assert_eq!(
        expected,
        format!("dash_v2_feeds_{}", md5_hex("dashboard_primary_de_DE"))
    );
    assert_eq!(expected.len(), "dash_v2_feeds_".len() + 32);
    let journal = world.fired();
    assert!(
        journal.contains(&format!("get_transient:{expected}")),
        "{journal:?}"
    );
    assert_eq!(world.helpers.set_transients.borrow()[0].0, expected);
}

/// A cached answer with `feeds` is answered as stored: no filter, no feed, no write (Review Focus 5).
#[test]
fn news_cache_hit_skips_filters() {
    let world = world();
    let cached = Value::map([
        (
            "feeds",
            Value::List(vec![Value::map([
                ("type", s("news")),
                ("extra", s("kept")),
            ])]),
        ),
        ("other", Value::Int(1)),
    ]);
    world
        .helpers
        .transients
        .borrow_mut()
        .insert(key("en_US"), cached.clone());

    assert_eq!(news(&world), cached);
    assert!(world.hooks.calls.borrow().is_empty());
    assert!(world.dashboard_calls.borrow().is_empty());
    assert!(world.helpers.set_transients.borrow().is_empty());
}

/// A cached value without `feeds` (or not an array) is a miss.
#[test]
fn news_cache_without_feeds_is_a_miss() {
    for stored in [
        Value::map([("other", Value::Int(1))]),
        Value::map([("feeds", Value::Null)]),
        s("feeds"),
    ] {
        let world = world();
        world
            .helpers
            .transients
            .borrow_mut()
            .insert(key("en_US"), stored);
        news(&world);
        assert_eq!(*world.hooks.filters.borrow(), FILTERS);
    }
}

/// The seven filters fire in order with the reference's defaults, and their answers choose the feeds:
/// `dashboard_secondary_feed` the planet's URL, `dashboard_secondary_items` outside 1–20 asks for 10.
#[test]
fn news_filters_in_order_and_honoured() {
    let world = world();
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook: &str, _: &[Value]| match hook {
        "dashboard_secondary_feed" => Some(s("https://example.org/acme/feed/")),
        "dashboard_secondary_items" => Some(Value::Int(25)),
        "dashboard_primary_title" => Some(Value::Int(7)),
        _ => None,
    }));
    answer(
        &world,
        "https://example.org/acme/feed/",
        Ok(feed("acme", 12)),
    );

    let news = news(&world);

    assert_eq!(*world.hooks.filters.borrow(), FILTERS);
    let args: Vec<(String, Vec<Value>)> = world.hooks.calls.borrow().clone();
    assert_eq!(
        args.iter().map(|(_, a)| a.clone()).collect::<Vec<_>>(),
        [
            vec![s("https://wordpress.org/news/")],
            vec![s(NEWS_FEED)],
            vec![s("WordPress Blog")],
            vec![s("https://planet.wordpress.org/")],
            vec![s(PLANET_FEED)],
            vec![s("Other WordPress News")],
            vec![Value::Int(3)],
        ]
    );
    assert_eq!(
        *world.feeds.asked.borrow(),
        [
            (NEWS_FEED.to_owned(), 2),
            ("https://example.org/acme/feed/".to_owned(), 10)
        ]
    );
    let feeds = feeds(&news);
    // `(string)` of the filter's answer.
    assert_eq!(feeds[0].get("title"), Some(&s("7")));
    assert_eq!(items(&feeds[1]).len(), 10);
    assert_eq!(items(&feeds[1])[0].get("title"), Some(&s("acme & post 1")));

    // `1` is honoured.
    let world = self::world();
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook: &str, _: &[Value]| {
        (hook == "dashboard_secondary_items").then(|| s("1"))
    }));
    answer(&world, PLANET_FEED, Ok(feed("planet", 3)));
    let news = self::news(&world);
    assert_eq!(items(&self::feeds(&news)[1]).len(), 1);
    assert_eq!(world.feeds.asked.borrow()[1].1, 1);
}

/// A feed that fails answers its error, its items empty, and the answer is still cached for twelve hours.
#[test]
fn news_errors_cached() {
    let world = world();
    answer(
        &world,
        NEWS_FEED,
        Err(FeedError::Failed {
            message: "A feed could not be found at `https://wordpress.org/news/feed/`.".to_owned(),
        }),
    );
    answer(&world, PLANET_FEED, Ok(feed("planet", 1)));

    let news = news(&world);
    let feeds = feeds(&news);

    assert_eq!(
        feeds[0].get("error"),
        Some(&s(
            "A feed could not be found at `https://wordpress.org/news/feed/`."
        ))
    );
    assert_eq!(feeds[0].get("items"), Some(&Value::List(Vec::new())));
    assert_eq!(feeds[0].get("empty"), Some(&Value::Bool(false)));
    assert_eq!(
        items(&feeds[1]),
        [item("planet & post 1", "https://example.org/planet/1")]
    );
    assert_eq!(
        *world.helpers.set_transients.borrow(),
        [(key("en_US"), news.clone(), 43200)]
    );
}

/// Leading characters before `http` (any case) are dropped from a link; a link without one is emptied.
#[test]
fn news_link_junk_stripped() {
    let world = world();
    let links = [
        "  \thttp://a/",
        "xxHTTPS://b/<b>c</b>",
        "no-scheme",
        "\u{e9} http://d/",
        "x0",
    ];
    answer(&world, NEWS_FEED, Ok(feeds_of(&links)));
    answer(&world, PLANET_FEED, Ok(feeds_of(&links)));
    world
        .hooks
        .respond
        .replace(Some(Rc::new(|hook: &str, _: &[Value]| {
            (hook == "dashboard_secondary_items").then(|| Value::Int(5))
        })));

    let news = news(&world);
    let urls: Vec<Option<Value>> = items(&feeds(&news)[1])
        .iter()
        .map(|i| i.get("url").cloned())
        .collect();
    assert_eq!(
        urls,
        [
            Some(s("http://a/")),
            Some(s("HTTPS://b/c")),
            Some(s("")),
            Some(s("http://d/")),
            // `empty( '0' )` stops the loop.
            Some(s("0")),
        ]
    );
}

fn feeds_of(links: &[&str]) -> FeedItems {
    FeedItems {
        quantity: links.len() as u64,
        items: links
            .iter()
            .map(|link| FeedItem {
                title: "t".to_owned(),
                link: (*link).to_owned(),
            })
            .collect(),
    }
}

/// A title that is empty once its tags are stripped and it is trimmed is "Untitled".
#[test]
fn news_untitled() {
    let world = world();
    answer(
        &world,
        NEWS_FEED,
        Ok(FeedItems {
            quantity: 2,
            items: vec![
                FeedItem {
                    title: "<b> \n</b>".to_owned(),
                    link: "https://example.org/1".to_owned(),
                },
                FeedItem {
                    title: "  <em>Hello</em> &lt;world&gt; ".to_owned(),
                    link: "https://example.org/2".to_owned(),
                },
            ],
        }),
    );
    let news = news(&world);
    assert_eq!(
        items(&feeds(&news)[0]),
        [
            item("Untitled", "https://example.org/1"),
            item("Hello <world>", "https://example.org/2"),
        ]
    );
}

/// A filter that fails ends the request with its failure; nothing is fetched or cached after it.
#[test]
fn news_failing_filter_answers_failure() {
    let world = world();
    *world.hooks.fail.borrow_mut() = Some((
        "dashboard_secondary_link".to_owned(),
        ShellFailure::Died {
            message: "stop".to_owned(),
            status: 500,
        },
    ));
    match run(&world, Some(1)) {
        Err(AdminError::Handler {
            code,
            message,
            status,
        }) => {
            assert_eq!(
                (code.as_str(), message.as_str(), status),
                ("wp_die", "stop", 500)
            )
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(*world.hooks.filters.borrow(), FILTERS[..4]);
    assert!(world.feeds.asked.borrow().is_empty());
    assert!(world.helpers.set_transients.borrow().is_empty());
}

/// Unbound, a miss answers no feed and names the area; no filter fires and nothing is cached (R1).
#[test]
fn news_unbound_unavailable_no_filters() {
    let world = world();
    world.unbind("feeds");
    assert_eq!(
        news(&world),
        Value::map([
            ("feeds", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![s("feeds")])),
        ])
    );
    assert!(world.hooks.calls.borrow().is_empty());
    assert!(world.dashboard_calls.borrow().is_empty());
    assert!(world.helpers.set_transients.borrow().is_empty());
}

#[test]
fn news_signed_out_401() {
    let world = world();
    match run(&world, None) {
        Err(AdminError::Handler { code, status, .. }) => {
            assert_eq!((code.as_str(), status), ("rest_not_logged_in", 401))
        }
        other => panic!("{other:?}"),
    }
    assert!(world.hooks.calls.borrow().is_empty());
    assert!(world.dashboard_calls.borrow().is_empty());
    assert!(world.helpers.set_transients.borrow().is_empty());
    assert_eq!(world.fired(), ["define_admin_context"]);
}
