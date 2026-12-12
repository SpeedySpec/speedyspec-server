//! The Activity widget's data: `_wp_admin_dashboard_activity()` ([`activity`]), over its two lists,
//! `_wp_admin_dashboard_recent_posts()` (Publishing Soon and Recently Published, [`recent_posts`]) and
//! `_wp_admin_dashboard_on_this_day()` (Published On This Day, [`on_this_day`]).
//!
//! The posts come through the ports (`DashboardSetup::on_this_day_posts`, `Posts` for a post's author) and the
//! reference's `new WP_Query()` loop through `ContentHelpers::post_loop` (the `posts` area's `PostQuery` gating it);
//! the template tags each row reads through `ContentHelpers`.
//! Every format a gettext filter can supply (`_x( '%1$s, %2$s', 'dashboard' )`, "Edit “%s”", "View “%s”", "by %s") is
//! formatted by PHP's `sprintf` (`ContentHelpers::sprintf`); the dates by WordPress (`get_the_date()`, `date_i18n()`).
//!
//! Pattern: Transaction Script (one function per reference function).

use std::cell::OnceCell;

use chrono::{DateTime, NaiveDate};
use speedyspec_admin_content::ContentPorts;
use speedyspec_admin_content::errors::{checked, failed, port_failed, require};
use speedyspec_admin_contracts::AdminError;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_posts_contracts::{Filter, PostId, PostRef, Posts};

use super::{WidgetOutcome, outcome_of, widget_failed};
use crate::text::{dashboard_path, dashboard_text};

/// An id as a JSON integer (ids beyond `PHP_INT_MAX` do not exist).
fn int(id: u64) -> Value {
    Value::Int(i64::try_from(id).unwrap_or(i64::MAX))
}

/// PHP's `trim()`: spaces, tabs, line breaks, NUL and vertical tabs, nothing else.
fn php_trim(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\0', '\u{0b}'])
}

/// PHP's `gmdate( $format, $time )` for the two formats the widget compares (`Y-m-d`, `Y`, as chrono's `%Y-%m-%d`
/// and `%Y`); `""` for a time out of chrono's range.
fn gmdate(time: i64, format: &str) -> String {
    DateTime::from_timestamp(time, 0).map_or_else(String::new, |t| t.format(format).to_string())
}

/// `_wp_admin_dashboard_activity()` for the signed-in `user`: `{future, published, onThisDay, empty}`. Every area it
/// reads is resolved first: `posts` (the post query and the posts) and `dashboard` (the on-this-day posts) unbound
/// make the widget unavailable, and nothing is called.
pub fn activity(p: &ContentPorts, user: u64) -> WidgetOutcome {
    match build(p, user) {
        Ok(data) => WidgetOutcome::Data(data),
        Err(error) => outcome_of(error),
    }
}

fn build(p: &ContentPorts, user: u64) -> Result<Value, AdminError> {
    // The post query is the `posts` area's gate: the loop itself runs in PHP (`ContentHelpers::post_loop`).
    require(&p.post_query, "posts")?;
    let posts = require(&p.posts, "posts")?;
    let dashboard = require(&p.dashboard, "dashboard")?;

    let on_this_day_posts = dashboard.on_this_day_posts().map_err(|_| widget_failed())?;
    let future = recent_posts(p, user, 5, "future", "ASC", &[])?;
    let published = recent_posts(p, user, 5, "publish", "DESC", &on_this_day_posts)?;
    let on_this_day = on_this_day(p, posts.as_ref(), user, &on_this_day_posts)?;
    let empty = future.is_empty() && published.is_empty() && on_this_day.is_empty();
    checked(
        p,
        Ok(Value::map([
            ("future", Value::List(future)),
            ("published", Value::List(published)),
            ("onThisDay", Value::List(on_this_day)),
            ("empty", Value::Bool(empty)),
        ])),
    )
}

/// `_wp_admin_dashboard_recent_posts( array( 'max', 'status', 'order', 'exclude' ) )`: the reference's query (`perm`
/// `editable` for `future`, else `readable`; `post__not_in` only when there is something to exclude), through
/// `dashboard_recent_posts_query_args`, run as a `new WP_Query()` loop (`ContentHelpers::post_loop`: `the_post()` per
/// row, then `wp_reset_postdata()`); each post `{id, date, title, url, ariaLabel}`. The
/// date is "Today" or "Tomorrow" against the site's day, else the day (with the year when it is another year), then
/// the time (`get_the_time()`); the URL the editor's for a user who may edit the post, else the permalink.
pub fn recent_posts(
    p: &ContentPorts,
    user: u64,
    max: i64,
    status: &str,
    order: &str,
    exclude: &[u64],
) -> Result<Vec<Value>, AdminError> {
    let h = p.helpers.as_ref();
    let perm = if status == "future" {
        "editable"
    } else {
        "readable"
    };
    let mut args = vec![
        ("post_type", Value::from("post")),
        ("post_status", Value::from(status)),
        ("orderby", Value::from("date")),
        ("order", Value::from(order)),
        ("posts_per_page", Value::Int(max)),
        ("no_found_rows", Value::Bool(true)),
        ("cache_results", Value::Bool(true)),
        ("perm", Value::from(perm)),
    ];
    if !exclude.is_empty() {
        args.push((
            "post__not_in",
            Value::List(exclude.iter().map(|id| int(*id)).collect()),
        ));
    }
    let args = p
        .hooks
        .apply_filters("dashboard_recent_posts_query_args", &[Value::map(args)])
        .map_err(|failure| failed(p, failure))?;

    // The site's day, read once the query has posts and before the first `the_post()`, where the reference reads it.
    let days: OnceCell<(String, String, String)> = OnceCell::new();
    let no_days = Default::default();
    let mut started = || {
        let today = h.current_time("Y-m-d");
        // `current_datetime()->modify( '+1 day' )`: the site's day after today.
        let tomorrow = NaiveDate::parse_from_str(&today, "%Y-%m-%d")
            .ok()
            .and_then(|day| day.succ_opt())
            .map_or_else(String::new, |day| day.format("%Y-%m-%d").to_string());
        let year = h.current_time("Y");
        let _ = days.set((today, tomorrow, year));
        Ok(())
    };
    let rows = h.post_loop(&args, &mut started, &mut |id| {
        let (today, tomorrow, year) = days.get().unwrap_or(&no_days);
        // Each tag, called with the row's id, reads the loop's own post (`$GLOBALS['post']`), as the reference's
        // argument-less calls do.
        let date = match h.post_timestamp(id) {
            None => h.post_date(id, &h.translate("M jS Y")),
            Some(time) if gmdate(time, "%Y-%m-%d") == *today => h.translate("Today"),
            Some(time) if gmdate(time, "%Y-%m-%d") == *tomorrow => h.translate("Tomorrow"),
            Some(time) if gmdate(time, "%Y") != *year => h.date_i18n(&h.translate("M jS Y"), time),
            Some(time) => h.date_i18n(&h.translate("M jS"), time),
        };
        let link = if p.identity.can(Some(user), "edit_post", &[int(id)]) {
            h.edit_post_link(id, "display").unwrap_or_default()
        } else {
            h.permalink(id)
        };
        let title = h.draft_or_post_title(id);
        let date = h.sprintf(
            &h.translate_with_context("%1$s, %2$s", "dashboard"),
            &[Value::from(date), Value::from(h.post_time(id, ""))],
        );
        let aria_label = h.sprintf(
            &h.translate("Edit &#8220;%s&#8221;"),
            &[Value::from(title.as_str())],
        );
        Ok(Value::map([
            ("id", int(id)),
            ("date", Value::from(date)),
            ("title", Value::from(dashboard_text(h, &title))),
            (
                "url",
                Value::from(dashboard_path(h, p.multisite, &dashboard_text(h, &link))),
            ),
            ("ariaLabel", Value::from(dashboard_text(h, &aria_label))),
        ]))
    })?;
    checked(p, Ok(rows))
}

/// `_wp_admin_dashboard_on_this_day( $posts )`: each post `{id, date, title, url, ariaLabel, author}`. An untitled
/// post is "(no title)", with its excerpt's first fifteen words for a user who may read it when it needs no password;
/// `author` is "by Name" when another user wrote it (whether or not the post needs a password, as the reference).
pub fn on_this_day(
    p: &ContentPorts,
    posts: &dyn Posts,
    user: u64,
    ids: &[u64],
) -> Result<Vec<Value>, AdminError> {
    let h = p.helpers.as_ref();
    let mut rows = Vec::with_capacity(ids.len());
    for &id in ids {
        let date = h.post_date(id, &h.translate("M jS, Y"));
        let mut title = h.post_title(id);
        if php_trim(&title).is_empty() {
            title = h.translate("(no title)");
            if p.identity.can(Some(user), "read_post", &[int(id)]) && !h.post_password_required(id)
            {
                let excerpt = h.post_excerpt(id);
                if !excerpt.is_empty() {
                    title = format!("{title} {}", h.trim_words(&excerpt, 15));
                }
            }
        }

        let can_edit = p.identity.can(Some(user), "edit_post", &[int(id)]);
        let link = if can_edit {
            h.edit_post_link(id, "display").unwrap_or_default()
        } else {
            h.permalink(id)
        };
        let aria_format = if can_edit {
            "Edit &#8220;%s&#8221;"
        } else {
            "View &#8220;%s&#8221;"
        };
        let aria_label = h.sprintf(&h.translate(aria_format), &[Value::from(title.as_str())]);

        // `$post->post_author` of the post `wp_dashboard_on_this_day_get_posts()` gave.
        let author_id = posts
            .get(PostRef::Id(PostId(id)), Filter::Raw)
            .or_else(|_| port_failed(p))?
            .map_or(0, |post| post.author);
        let author_name = if author_id > 0 {
            h.author_display_name(author_id)
        } else {
            String::new()
        };
        let author = if !php_trim(&author_name).is_empty() && user != author_id {
            Value::from(h.sprintf(&h.translate("by %s"), &[Value::from(author_name)]))
        } else {
            Value::Null
        };

        rows.push(Value::map([
            ("id", int(id)),
            ("date", Value::from(date)),
            ("title", Value::from(dashboard_text(h, &title))),
            (
                "url",
                Value::from(dashboard_path(h, p.multisite, &dashboard_text(h, &link))),
            ),
            ("ariaLabel", Value::from(dashboard_text(h, &aria_label))),
            ("author", author),
        ]));
    }
    checked(p, Ok(rows))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_as_php() {
        assert_eq!(php_trim(" \t\n\r\0\u{0b}x \u{a0}"), "x \u{a0}");
    }

    #[test]
    fn gmdate_formats() {
        assert_eq!(gmdate(0, "%Y-%m-%d"), "1970-01-01");
        assert_eq!(gmdate(86_399, "%Y"), "1970");
    }
}
