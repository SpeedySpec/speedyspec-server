//! The WordPress News of the Events and News widget: `wp_admin_get_dashboard_news()` ([`dashboard_news`]) and
//! `_wp_admin_dashboard_feed_items()` ([`feed_items`]).
//!
//! `fetch_feed()` (SimplePie, its own cache and `wp_feed_options`) is the `Feeds` contract. The answer is kept in a
//! transient for twelve hours per user locale, read and written through `ContentHelpers`, as the reference keeps it;
//! the seven `dashboard_*` filters fire on a miss only.
//!
//! Pattern: Transaction Script ([`dashboard_news`], [`feed_items`]).

use md5::{Digest, Md5};
use speedyspec_admin_content::errors::{checked, failed};
use speedyspec_admin_content::{ContentPorts, php_string};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::{php_int, truthy};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::Feeds;

use crate::text::dashboard_text;

/// The area the feeds need.
pub const AREA: &str = "feeds";

/// The answer's lifetime in the cache: `12 * HOUR_IN_SECONDS`.
const CACHE_LIFETIME: i64 = 12 * 3600;

/// The WordPress News items listed (the `news` feed's `items`, not filtered).
const NEWS_ITEMS: i64 = 2;

/// PHP's `md5( $text )`: 32 lowercase hexadecimal characters.
fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The transient the answer is kept in: `dash_v2_feeds_` and `md5( 'dashboard_primary_' . get_user_locale() )`.
pub fn cache_key(locale: &str) -> String {
    format!(
        "dash_v2_feeds_{}",
        md5_hex(&format!("dashboard_primary_{locale}"))
    )
}

/// PHP's `(int)` of what a filter answered: an array is 1 when it has an element, else as [`php_int`].
fn int_of(value: &Value) -> i64 {
    match value {
        Value::List(_) | Value::Map(_) => i64::from(truthy(value)),
        other => php_int(other),
    }
}

/// PHP's `trim()`: spaces, tabs, line ends, NUL and vertical tabs off both ends.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\x0b'])
}

/// `while ( ! empty( $link ) && stristr( $link, 'http' ) !== $link ) { $link = substr( $link, 1 ); }`: leading
/// bytes dropped until the link starts with `http` (any case), is empty or is `'0'` (empty to PHP). Each place it
/// stops is a character boundary (an ASCII byte, or the end).
fn from_http(link: &str) -> &str {
    let bytes = link.as_bytes();
    let mut start = 0;
    while start < bytes.len() {
        let rest = &bytes[start..];
        if rest == b"0" || (rest.len() >= 4 && rest[..4].eq_ignore_ascii_case(b"http")) {
            break;
        }
        start += 1;
    }
    &link[start..]
}

/// `wp_admin_get_dashboard_news()`: the cached answer when the transient holds one with `feeds`; otherwise the seven
/// `dashboard_*` filters in the reference's order, each feed's items ([`feed_items`]), and the answer kept twelve
/// hours (errors included). With the feeds unbound, a miss answers `{feeds: [], unavailable: ["feeds"]}`, fires no
/// filter and keeps nothing (R1). A filter that fails ends the request with its failure, as in PHP.
pub fn dashboard_news(p: &ContentPorts) -> Result<Value, AdminError> {
    let key = cache_key(&p.helpers.user_locale());
    let cached = p.helpers.get_transient(&key);
    // A `locale` or `transient_*` filter that died or threw ends the request here, as it would in PHP.
    checked(p, Ok(()))?;
    if let Some(cached @ Value::Map(_)) = cached
        && cached
            .get("feeds")
            .is_some_and(|feeds| *feeds != Value::Null)
    {
        return Ok(cached);
    }

    let Some(feeds) = p.feeds.clone() else {
        return Ok(Value::map([
            ("feeds", Value::List(Vec::new())),
            ("unavailable", Value::List(vec![Value::from(AREA)])),
        ]));
    };

    let filter = |hook: &str, value: Value| {
        p.hooks
            .apply_filters(hook, &[value])
            .map_err(|failure| failed(p, failure))
    };
    let text = |english: &str| Value::from(p.helpers.translate(english));
    let news_link = filter(
        "dashboard_primary_link",
        text("https://wordpress.org/news/"),
    )?;
    let news_url = filter(
        "dashboard_primary_feed",
        text("https://wordpress.org/news/feed/"),
    )?;
    let news_title = filter("dashboard_primary_title", text("WordPress Blog"))?;
    let planet_link = filter(
        "dashboard_secondary_link",
        text("https://planet.wordpress.org/"),
    )?;
    let planet_url = filter(
        "dashboard_secondary_feed",
        text("https://planet.wordpress.org/feed/"),
    )?;
    let planet_title = filter("dashboard_secondary_title", text("Other WordPress News"))?;
    let planet_items = filter("dashboard_secondary_items", Value::Int(3))?;

    let mut list = Vec::with_capacity(2);
    for (kind, link, url, title, items) in [
        ("news", news_link, news_url, news_title, NEWS_ITEMS),
        (
            "planet",
            planet_link,
            planet_url,
            planet_title,
            int_of(&planet_items),
        ),
    ] {
        let mut feed = Value::map([
            ("type", Value::from(kind)),
            ("link", Value::from(php_string(&link))),
            ("title", Value::from(php_string(&title))),
        ]);
        if let (Value::Map(map), Value::Map(found)) = (
            &mut feed,
            feed_items(p, feeds.as_ref(), &php_string(&url), items),
        ) {
            map.extend(found);
        }
        // A `clean_url` filter (or another helper's) that died or threw ends the request here, before the next feed
        // is fetched and before anything is kept, as it would in PHP.
        list.push(checked(p, Ok(feed))?);
    }
    let news = Value::map([("feeds", Value::List(list))]);

    p.helpers.set_transient(&key, &news, CACHE_LIFETIME);
    // A `set_transient` hook that died or threw: the request ends with it.
    checked(p, Ok(news))
}

/// `_wp_admin_dashboard_feed_items( $url, $items )`: `{items, error, empty}`. A feed that fails answers its error;
/// `items` outside 1–20 is 10; a feed with no item is `empty`. Each item's link starts at its `http`, and its title is
/// text (`Untitled` when there is none).
pub fn feed_items(p: &ContentPorts, feeds: &dyn Feeds, url: &str, items: i64) -> Value {
    let answer = |items: Vec<Value>, error: Value, empty: bool| {
        Value::map([
            ("items", Value::List(items)),
            ("error", error),
            ("empty", Value::Bool(empty)),
        ])
    };

    let items = if (1..=20).contains(&items) { items } else { 10 };
    // `items` is 1 to 20.
    let max = items as usize;
    let feed = match feeds.fetch(url, max) {
        Ok(feed) => feed,
        Err(error) => return answer(Vec::new(), Value::from(error.to_string()), false),
    };
    if feed.quantity == 0 {
        return answer(Vec::new(), Value::Null, true);
    }

    let listed = feed
        .items
        .iter()
        .take(max)
        .map(|item| {
            let link = from_http(&item.link);
            let title = dashboard_text(
                p.helpers.as_ref(),
                php_trim(&p.helpers.strip_tags(&item.title)),
            );
            let title = if title.is_empty() {
                p.helpers.translate("Untitled")
            } else {
                title
            };
            let url = p.helpers.sanitize_url(&p.helpers.strip_tags(link));
            Value::map([("title", Value::from(title)), ("url", Value::from(url))])
        })
        .collect();
    answer(listed, Value::Null, false)
}
