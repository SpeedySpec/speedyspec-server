//! A `WP_Query` object's properties as [`QueryState`], and back (Data Mapper).
//!
//! The properties are read with `get_object_vars()` in `WP_Query`'s scope, never the object's own class's, so a
//! subclass's object gives its private `WP_Query` slots (`query_vars_hash`, `stopwords`, `compat_fields`…) as
//! WordPress's methods see them. A declared property the object lacks (one `init()` unset) is `None`. Each value is
//! kept as the object holds it (a `PhpValue`, objects as the live markers), so a property the rules left alone keeps
//! its value and type.
//!
//! [`write`] assigns only what changed between two states and `unset()`s what became `None`; an array property is
//! changed entry by entry where it can be, so references inside it survive. A property a plugin added is not in the
//! state, so it is left as it is.

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_query_contracts::{QueryFlags, QueryState, Slot};

use crate::codec::{Thrown, from_php, helper, string, to_php};
use crate::field_mask::FieldMask;
use crate::state::read as read_vars;

/// The class that declares `WP_Query`'s properties, whose scope reads and writes them.
pub(crate) const QUERY_CLASS: &str = "WP_Query";

thread_local! {
    /// How many times an object's state was read ([`read_classed`]) and written ([`write`], only where something
    /// changed), for the tests that count them.
    static COUNTS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// The reads and writes of a `WP_Query`'s state so far in this thread: `(reads, writes)`.
#[cfg(feature = "test-hooks")]
pub(crate) fn counts() -> (u64, u64) {
    COUNTS.with(std::cell::Cell::get)
}

fn count(read: u64, written: u64) {
    COUNTS.with(|c| {
        let (r, w) = c.get();
        c.set((r + read, w + written));
    });
}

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
    count(1, 0);
    let (class, vars) = read_vars(object, QUERY_CLASS)?;
    fields_read(&vars);
    Ok((class, state_of(&vars)?))
}

/// A `WP_Query`'s properties as the state, read in `WP_Query`'s scope.
pub(crate) fn read(object: &Value) -> Result<QueryState, Thrown> {
    read_classed(object).map(|(_, state)| state)
}

/// A `WP_Query`'s class and the properties `mask` maps, as the state (every other property unset to the rules),
/// read in `WP_Query`'s scope: only those cross from PHP.
pub(crate) fn read_masked(
    object: &Value,
    mask: &FieldMask,
) -> Result<(String, QueryState), Thrown> {
    count(1, 0);
    let names = Value::Array(
        mask.0
            .iter()
            .map(|name| (Key::Str((*name).into()), Value::Bool(true)))
            .collect(),
    );
    let answer = helper("query_read_fields", &[object.clone(), names])?;
    let Value::Array(pair) = answer.read().into_owned() else {
        return Err(Thrown(None));
    };
    let mut pair = pair.into_iter().map(|(_, v)| v);
    let class = match pair.next().map(|v| v.read().into_owned()) {
        Some(Value::Str(s)) => s,
        _ => String::new(),
    };
    let vars = match pair.next().map(|v| v.read().into_owned()) {
        Some(Value::Array(items)) => items,
        _ => Vec::new(),
    };
    fields_read(&vars);
    Ok((class, state_of(&vars)?))
}

/// As [`read_masked`], or a whole read where there is no mask.
pub(crate) fn read_with(object: &Value, mask: Option<&FieldMask>) -> Result<QueryState, Thrown> {
    match mask {
        Some(mask) => read_masked(object, mask).map(|(_, state)| state),
        None => read(object),
    }
}

/// Writes what changed from `before` to `after`, as [`write`] does, for a state read through `mask`: a debug build
/// checks that nothing outside the mask changed, since it was never read and must never be written.
pub(crate) fn write_masked(
    object: &Value,
    before: &QueryState,
    after: &QueryState,
    whole: &[&str],
    mask: Option<&FieldMask>,
) -> Result<(), Thrown> {
    if let Some(mask) = mask {
        debug_assert!(
            crate::field_mask::untouched_outside(mask, before, after),
            "a masked native changed a property outside its mask {:?}",
            mask.0
        );
    }
    write(object, before, after, whole)
}

thread_local! {
    /// The property names read and written since the tests last took them.
    static FIELDS: std::cell::RefCell<(Vec<String>, Vec<String>)> =
        const { std::cell::RefCell::new((Vec::new(), Vec::new())) };
    /// Whether the names read, written and called are noted (`test-hooks` only; on unless a bench turns it off).
    static NAMES_LOGGED: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether the `test-hooks` name logs are kept on this thread: never without the feature.
pub(crate) fn names_logged() -> bool {
    cfg!(feature = "test-hooks") && NAMES_LOGGED.with(std::cell::Cell::get)
}

/// Turns this thread's `test-hooks` name logs on or off.
#[cfg(feature = "test-hooks")]
pub(crate) fn log_names(on: bool) {
    NAMES_LOGGED.with(|l| l.set(on));
}

/// Notes the names read, for the tests (`test-hooks` only).
fn fields_read(vars: &[(Key, Value)]) {
    if names_logged() {
        FIELDS.with(|f| {
            let mut f = f.borrow_mut();
            for (key, _) in vars {
                if let Key::Str(name) = key {
                    f.0.push(name.clone());
                }
            }
        });
    }
}

/// Notes the names written, for the tests (`test-hooks` only).
fn fields_written(names: impl Iterator<Item = String>) {
    if names_logged() {
        FIELDS.with(|f| f.borrow_mut().1.extend(names));
    }
}

/// The property names read and written since the last call, `(read, written)`, each in order with repeats.
#[cfg(feature = "test-hooks")]
pub(crate) fn take_fields() -> (Vec<String>, Vec<String>) {
    FIELDS.with(|f| std::mem::take(&mut *f.borrow_mut()))
}

/// One change inside an array: an entry at `path` (the keys from the array down) assigned, or unset (`None`).
pub(crate) type EntryChange = (Vec<PhpKey>, Option<PhpValue>);

/// The changes from `old` to `new` of an array, entry by entry, as PHP's own in-place writes would leave it: kept
/// entries in their places (an entry that changed and is an array in both, recursively), removed ones unset, added
/// ones appended in order. `None` where `new`'s order cannot be reached that way (it is assigned whole).
pub(crate) fn entry_changes(
    old: &[(PhpKey, PhpValue)],
    new: &[(PhpKey, PhpValue)],
) -> Option<Vec<EntryChange>> {
    let mut out = Vec::new();
    changes_at(&[], old, new, &mut out).then_some(out)
}

fn changes_at(
    path: &[PhpKey],
    old: &[(PhpKey, PhpValue)],
    new: &[(PhpKey, PhpValue)],
    out: &mut Vec<EntryChange>,
) -> bool {
    let in_new = |k: &PhpKey| new.iter().any(|(key, _)| key == k);
    let kept: Vec<&PhpKey> = old.iter().map(|(k, _)| k).filter(|k| in_new(k)).collect();
    if new.len() < kept.len()
        || new.iter().zip(&kept).any(|((k, _), kept)| k != *kept)
        || new[kept.len()..]
            .iter()
            .any(|(k, _)| old.iter().any(|(key, _)| key == k))
    {
        return false;
    }
    let at = |key: &PhpKey| {
        let mut path = path.to_vec();
        path.push(key.clone());
        path
    };
    for (key, _) in old.iter().filter(|(k, _)| !in_new(k)) {
        out.push((at(key), None));
    }
    for (key, value) in new {
        let before = old.iter().find(|(k, _)| k == key).map(|(_, v)| v);
        if before == Some(value) {
            continue;
        }
        if let (Some(PhpValue::Array(was)), PhpValue::Array(now)) = (before, value) {
            let mut nested = Vec::new();
            if changes_at(&at(key), was, now, &mut nested) {
                out.extend(nested);
                continue;
            }
        }
        out.push((at(key), Some(value.clone())));
    }
    true
}

fn key_value(key: &PhpKey) -> Value {
    match key {
        PhpKey::Int(i) => Value::Int(*i),
        PhpKey::Str(s) => string(s),
    }
}

pub(crate) fn list(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// Entry changes as the PHP helpers take them: `[ name, path, assign?, value ]` each.
pub(crate) fn entry_values(name: &str, changes: Vec<EntryChange>) -> Result<Vec<Value>, Thrown> {
    changes
        .into_iter()
        .map(|(path, value)| {
            Ok(list(vec![
                Value::Str(name.into()),
                list(path.iter().map(key_value).collect()),
                Value::Bool(value.is_some()),
                value
                    .as_ref()
                    .map(to_php)
                    .transpose()?
                    .unwrap_or(Value::Null),
            ]))
        })
        .collect()
}

/// Writes to `object` what changed from `before` to `after`.
///
/// - A property that became `None` is unset.
/// - A property in `whole` (one the rules assigned a new value whole, [`QueryThis::replaced`]) is assigned whole, so
///   the references its old value held are gone, as PHP's assignment leaves them.
/// - An array property that stayed an array is changed entry by entry ([`entry_changes`]), so the references a
///   plugin keeps inside it (`$q->query_vars['x'] = &$y`) stay references, as WordPress's in-place writes keep them.
/// - Any other changed property is assigned whole.
///
/// Nothing is written when nothing changed.
///
/// [`QueryThis::replaced`]: speedyspec_wp_query::QueryThis::replaced
pub(crate) fn write(
    object: &Value,
    before: &QueryState,
    after: &QueryState,
    whole: &[&str],
) -> Result<(), Thrown> {
    // Nothing changed since the object last held the state: nothing to compare, nothing to write.
    if before == after && whole.is_empty() {
        return Ok(());
    }
    let mut assign = Vec::new();
    let mut unset = Vec::new();
    let mut entries = Vec::new();
    for ((name, old), (_, new)) in slots(before).into_iter().zip(slots(after)) {
        let replaced = whole.contains(&name);
        if old == new && !(replaced && new.is_some()) {
            continue;
        }
        match (old, new) {
            (Some(_), None) => unset.push(Value::Str(name.into())),
            (Some(PhpValue::Array(was)), Some(PhpValue::Array(now))) if !replaced => {
                match entry_changes(was, now) {
                    Some(changes) => entries.extend(entry_values(name, changes)?),
                    None => assign.push((
                        Key::Str(name.into()),
                        to_php(&PhpValue::Array(now.clone()))?,
                    )),
                }
            }
            (_, Some(value)) => assign.push((Key::Str(name.into()), to_php(value)?)),
            (None, None) => {}
        }
    }
    for (name, old, new) in [
        (
            "is_sitemap",
            before.flags.is_sitemap,
            after.flags.is_sitemap,
        ),
        ("is_random", before.flags.is_random, after.flags.is_random),
    ] {
        match (old == new, new) {
            (true, _) => {}
            (false, Some(b)) => assign.push((Key::Str(name.into()), Value::Bool(b))),
            (false, None) => unset.push(Value::Str(name.into())),
        }
    }
    if assign.is_empty() && unset.is_empty() && entries.is_empty() {
        return Ok(());
    }
    count(0, 1);
    fields_written(
        assign
            .iter()
            .filter_map(|(k, _)| match k {
                Key::Str(name) => Some(name.clone()),
                Key::Int(_) => None,
            })
            .chain(unset.iter().filter_map(|v| match v {
                Value::Str(name) => Some(name.clone()),
                _ => None,
            }))
            .chain(entries.iter().filter_map(|e| match e {
                Value::Array(parts) => match parts.first().map(|(_, v)| v) {
                    Some(Value::Str(name)) => Some(name.clone()),
                    _ => None,
                },
                _ => None,
            })),
    );
    helper(
        "query_write",
        &[
            object.clone(),
            Value::Array(assign),
            list(unset),
            list(entries),
        ],
    )
    .map(|_| ())
}
