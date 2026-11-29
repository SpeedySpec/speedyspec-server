//! A `WP_Query` object's properties as [`QueryState`], and back (Data Mapper).
//!
//! The properties are read with `get_object_vars()` in `WP_Query`'s scope, never the object's own class's, so a
//! subclass's object gives its private `WP_Query` slots (`query_vars_hash`, `stopwords`, `compat_fields`…) as
//! WordPress's methods see them. A declared property the object lacks (one `init()` unset) is `None`. Each value is
//! kept as the object holds it (a `PhpValue`, objects as the live markers), so a property the rules left alone keeps
//! its value and type.
//!
//! [`write`] assigns only what changed between two states and `unset()`s what became `None`; a property a plugin
//! added is not in the state, so it is left as it is.

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query_contracts::{QueryFlags, QueryState, Slot};

use crate::codec::{Thrown, from_php, helper, to_php};
use crate::state::read as read_vars;

/// The class that declares `WP_Query`'s properties, whose scope reads and writes them.
pub(crate) const QUERY_CLASS: &str = "WP_Query";

/// A typed `bool` property (`is_sitemap`, `is_random`) as the state holds it.
fn typed_bool(value: Option<PhpValue>) -> Option<bool> {
    value.map(|v| match v {
        PhpValue::Bool(b) => b,
        other => !speedyspec_php_serialize::semantics::is_empty(&other),
    })
}

/// Every property of `state` but the two typed ones, by name, in declaration order.
fn slots(state: &QueryState) -> Vec<(&'static str, &Slot)> {
    let f = &state.flags;
    vec![
        ("query", &state.query),
        ("query_vars", &state.query_vars),
        ("tax_query", &state.tax_query),
        ("meta_query", &state.meta_query),
        ("date_query", &state.date_query),
        ("queried_object", &state.queried_object),
        ("queried_object_id", &state.queried_object_id),
        ("request", &state.request),
        ("posts", &state.posts),
        ("post_count", &state.post_count),
        ("current_post", &state.current_post),
        ("before_loop", &state.before_loop),
        ("in_the_loop", &state.in_the_loop),
        ("post", &state.post),
        ("comments", &state.comments),
        ("comment_count", &state.comment_count),
        ("current_comment", &state.current_comment),
        ("comment", &state.comment),
        ("found_posts", &state.found_posts),
        ("max_num_pages", &state.max_num_pages),
        ("max_num_comment_pages", &state.max_num_comment_pages),
        ("is_single", &f.is_single),
        ("is_preview", &f.is_preview),
        ("is_page", &f.is_page),
        ("is_archive", &f.is_archive),
        ("is_date", &f.is_date),
        ("is_year", &f.is_year),
        ("is_month", &f.is_month),
        ("is_day", &f.is_day),
        ("is_time", &f.is_time),
        ("is_author", &f.is_author),
        ("is_category", &f.is_category),
        ("is_tag", &f.is_tag),
        ("is_tax", &f.is_tax),
        ("is_search", &f.is_search),
        ("is_feed", &f.is_feed),
        ("is_comment_feed", &f.is_comment_feed),
        ("is_trackback", &f.is_trackback),
        ("is_home", &f.is_home),
        ("is_privacy_policy", &f.is_privacy_policy),
        ("is_404", &f.is_404),
        ("is_embed", &f.is_embed),
        ("is_paged", &f.is_paged),
        ("is_admin", &f.is_admin),
        ("is_attachment", &f.is_attachment),
        ("is_singular", &f.is_singular),
        ("is_robots", &f.is_robots),
        ("is_favicon", &f.is_favicon),
        ("is_posts_page", &f.is_posts_page),
        ("is_post_type_archive", &f.is_post_type_archive),
        ("thumbnails_cached", &state.thumbnails_cached),
        ("query_vars_hash", &state.query_vars_hash),
        ("query_vars_changed", &state.query_vars_changed),
        (
            "allow_query_attachment_by_filename",
            &state.allow_query_attachment_by_filename,
        ),
        ("stopwords", &state.stopwords),
        ("compat_fields", &state.compat_fields),
        ("compat_methods", &state.compat_methods),
        ("query_cache_key", &state.query_cache_key),
    ]
}

/// A `WP_Query`'s state from the `get_object_vars()` pairs read in its scope.
fn state_of(vars: &[(Key, Value)]) -> Result<QueryState, Thrown> {
    let mut found = std::collections::HashMap::with_capacity(vars.len());
    for (key, value) in vars {
        if let Key::Str(name) = key {
            found.insert(name.as_str(), value);
        }
    }
    let mut slot =
        |name: &str| -> Result<Slot, Thrown> { found.remove(name).map(from_php).transpose() };
    let flags = QueryFlags {
        is_single: slot("is_single")?,
        is_preview: slot("is_preview")?,
        is_page: slot("is_page")?,
        is_archive: slot("is_archive")?,
        is_date: slot("is_date")?,
        is_year: slot("is_year")?,
        is_month: slot("is_month")?,
        is_day: slot("is_day")?,
        is_time: slot("is_time")?,
        is_author: slot("is_author")?,
        is_category: slot("is_category")?,
        is_tag: slot("is_tag")?,
        is_tax: slot("is_tax")?,
        is_search: slot("is_search")?,
        is_feed: slot("is_feed")?,
        is_comment_feed: slot("is_comment_feed")?,
        is_trackback: slot("is_trackback")?,
        is_home: slot("is_home")?,
        is_privacy_policy: slot("is_privacy_policy")?,
        is_404: slot("is_404")?,
        is_embed: slot("is_embed")?,
        is_paged: slot("is_paged")?,
        is_admin: slot("is_admin")?,
        is_attachment: slot("is_attachment")?,
        is_singular: slot("is_singular")?,
        is_robots: slot("is_robots")?,
        is_favicon: slot("is_favicon")?,
        is_sitemap: typed_bool(slot("is_sitemap")?),
        is_random: typed_bool(slot("is_random")?),
        is_posts_page: slot("is_posts_page")?,
        is_post_type_archive: slot("is_post_type_archive")?,
    };
    Ok(QueryState {
        query: slot("query")?,
        query_vars: slot("query_vars")?,
        tax_query: slot("tax_query")?,
        meta_query: slot("meta_query")?,
        date_query: slot("date_query")?,
        queried_object: slot("queried_object")?,
        queried_object_id: slot("queried_object_id")?,
        request: slot("request")?,
        posts: slot("posts")?,
        post_count: slot("post_count")?,
        current_post: slot("current_post")?,
        before_loop: slot("before_loop")?,
        in_the_loop: slot("in_the_loop")?,
        post: slot("post")?,
        comments: slot("comments")?,
        comment_count: slot("comment_count")?,
        current_comment: slot("current_comment")?,
        comment: slot("comment")?,
        found_posts: slot("found_posts")?,
        max_num_pages: slot("max_num_pages")?,
        max_num_comment_pages: slot("max_num_comment_pages")?,
        flags,
        thumbnails_cached: slot("thumbnails_cached")?,
        query_vars_hash: slot("query_vars_hash")?,
        query_vars_changed: slot("query_vars_changed")?,
        allow_query_attachment_by_filename: slot("allow_query_attachment_by_filename")?,
        stopwords: slot("stopwords")?,
        compat_fields: slot("compat_fields")?,
        compat_methods: slot("compat_methods")?,
        query_cache_key: slot("query_cache_key")?,
    })
}

/// A `WP_Query`'s class and its properties as the state, read in `WP_Query`'s scope.
pub(crate) fn read_classed(object: &Value) -> Result<(String, QueryState), Thrown> {
    let (class, vars) = read_vars(object, QUERY_CLASS)?;
    Ok((class, state_of(&vars)?))
}

/// A `WP_Query`'s properties as the state, read in `WP_Query`'s scope.
pub(crate) fn read(object: &Value) -> Result<QueryState, Thrown> {
    read_classed(object).map(|(_, state)| state)
}

/// Writes to `object` what changed from `before` to `after`: a changed property assigned, one that became `None`
/// unset. Nothing when nothing changed.
pub(crate) fn write(object: &Value, before: &QueryState, after: &QueryState) -> Result<(), Thrown> {
    let mut assign = Vec::new();
    let mut unset = Vec::new();
    let mut change = |name: &str, old: Option<Value>, new: Option<Value>, same: bool| {
        if same {
            return;
        }
        match new {
            Some(value) => assign.push((Key::Str(name.into()), value)),
            None if old.is_some() => {
                unset.push((Key::Int(unset.len() as i64), Value::Str(name.into())))
            }
            None => {}
        }
    };
    for ((name, old), (_, new)) in slots(before).into_iter().zip(slots(after)) {
        if old == new {
            continue;
        }
        let new = new.as_ref().map(to_php).transpose()?;
        change(name, old.as_ref().map(|_| Value::Null), new, false);
    }
    for (name, old, new) in [
        (
            "is_sitemap",
            before.flags.is_sitemap,
            after.flags.is_sitemap,
        ),
        ("is_random", before.flags.is_random, after.flags.is_random),
    ] {
        change(name, old.map(Value::Bool), new.map(Value::Bool), old == new);
    }
    if assign.is_empty() && unset.is_empty() {
        return Ok(());
    }
    helper(
        "query_write",
        &[object.clone(), Value::Array(assign), Value::Array(unset)],
    )
    .map(|_| ())
}
