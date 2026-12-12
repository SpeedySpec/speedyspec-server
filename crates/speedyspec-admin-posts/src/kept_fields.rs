//! What a Quick Edit save keeps of the post for the fields its caller left out (`_wp_admin_posts_inline_kept_fields()`),
//! and the inline data it reads them from (`_wp_admin_posts_inline_data()`).
//!
//! The classic form loads with the post's values and sends every field it prints; a field left out of a route's
//! `fields` is given what the form would have sent for it, so that it keeps the post as it is.
//!
//! Pattern: Transaction Script (one function per reference function), over the ports in `ContentPorts`.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use speedyspec_admin_content::errors::{checked, failed, internal, require};
use speedyspec_admin_content::{ContentPorts, FormValue, FormValues, HookArg, PostTypeInfo};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::truthy;
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::{get, is_empty};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_posts_contracts::{Post, PostEditing};
use speedyspec_wp_taxonomy_contracts::TaxonomyObject;

use crate::post_types::cap;

/// `wp_admin_inline_save_fields()`: the fields of the Quick Edit form a save takes from its caller, in the reference's
/// order.
pub(crate) const INLINE_FIELDS: [&str; 20] = [
    "post_title",
    "post_name",
    "mm",
    "jj",
    "aa",
    "hh",
    "mn",
    "ss",
    "post_author",
    "post_password",
    "keep_private",
    "post_category",
    "tax_input",
    "post_parent",
    "menu_order",
    "page_template",
    "comment_status",
    "ping_status",
    "_status",
    "sticky",
];

/// The date fields, in the order the kept fields fill them.
const DATE_FIELDS: [&str; 6] = ["aa", "mm", "jj", "hh", "mn", "ss"];

/// `_wp_admin_posts_inline_kept_fields( $post, $fields )`: `fields` (unslashed), with the form's values for those left
/// out. A post whose type is not registered keeps its fields as given.
pub(crate) fn inline_kept_fields(
    p: &ContentPorts,
    user: Option<u64>,
    post: &Post,
    mut fields: FormValues,
) -> Result<FormValues, AdminError> {
    let post_type = post.post_type.as_str();
    let Some(info) = p.helpers.post_type(post_type) else {
        return Ok(fields);
    };
    let can = |capability: &str| p.identity.can(user, capability, &[]);
    let supports = |feature: &str| info.supports.iter().any(|f| f == feature);
    let edit_others = can(&cap(&info, "edit_others_posts"));

    if !has(&fields, "comment_status") && supports("comments") && post.comment_status.is_open() {
        set(&mut fields, "comment_status", "open");
    }
    if !has(&fields, "ping_status") && supports("trackbacks") && post.ping_status.is_open() {
        set(&mut fields, "ping_status", "open");
    }
    if !has(&fields, "sticky")
        && post_type == "post"
        && can(&cap(&info, "publish_posts"))
        && edit_others
        && is_sticky(p, post.id.0)?
    {
        set(&mut fields, "sticky", "sticky");
    }
    if !has(&fields, "post_author") && (edit_others || !supports("author")) {
        set(&mut fields, "post_author", &post.author.to_string());
    }

    let editing = require(&p.post_editing, "post-editing")?;
    let taxonomies = object_taxonomies(p, post_type)?;
    let inline = inline_data(p, editing.as_ref(), post, &info, &taxonomies)?;

    // The date fields, which the form's script sends with `edit_date` (see `inline_save_post`).
    for part in DATE_FIELDS {
        if !has(&fields, part) {
            set(&mut fields, part, &inline.dates[part]);
        }
    }

    for taxonomy in &taxonomies {
        let name = taxonomy_name(taxonomy);
        let raw = &taxonomy.state.show_in_quick_edit;
        // _wp_admin_capture_value(): a callback that fails leaves the switch as registered.
        let show = match p.hooks.apply_filters(
            "quick_edit_show_taxonomy",
            &[
                php_value(raw),
                Value::from(name.as_str()),
                Value::from(post_type),
            ],
        ) {
            Ok(shown) => truthy(&shown),
            Err(_) => !is_empty(raw),
        };
        // A disabled checklist or a missing tag box sends nothing.
        if !show || !can(&assign_terms(taxonomy)) {
            continue;
        }
        if !is_empty(&taxonomy.state.hierarchical) {
            let checked = FormValue::List(
                inline
                    .terms
                    .get(&name)
                    .map(|ids| {
                        ids.iter()
                            .map(|id| FormValue::Text(id.to_string()))
                            .collect()
                    })
                    .unwrap_or_default(),
            );
            if name == "category" {
                if !has(&fields, "post_category") {
                    fields.0.insert("post_category".to_owned(), checked);
                }
            } else if !tax_input_has(&fields, &name) {
                tax_input_set(&mut fields, &name, checked);
            }
        } else if !tax_input_has(&fields, &name) {
            let tags = inline.tags.get(&name).cloned().unwrap_or_default();
            tax_input_set(&mut fields, &name, FormValue::Text(tags));
        }
    }

    Ok(fields)
}

/// What the kept fields read of `_wp_admin_posts_inline_data( $post )` (R-7A5: the format, template, password and
/// menu order are not read).
struct InlineData {
    /// `aa mm jj hh mn ss`, the post's date.
    dates: BTreeMap<&'static str, String>,
    /// The term ids, by hierarchical taxonomy shown in Quick Edit.
    terms: BTreeMap<String, Vec<u64>>,
    /// The term names, comma separated, by flat taxonomy shown in Quick Edit.
    tags: BTreeMap<String, String>,
}

/// `_wp_admin_posts_inline_data( $post )` for a post whose type is registered: `editable_slug` fires (a failing
/// callback leaves the slug), `is_sticky` for a non-hierarchical type, the date parts, then each object taxonomy shown
/// in Quick Edit's terms.
fn inline_data(
    p: &ContentPorts,
    editing: &dyn PostEditing,
    post: &Post,
    info: &PostTypeInfo,
    taxonomies: &[TaxonomyObject],
) -> Result<InlineData, AdminError> {
    let slug = String::from_utf8_lossy(post.name.as_bytes()).into_owned();
    // _wp_admin_capture_value(): the editable slug falls back to the post's; Quick Edit's kept fields never use it.
    let _editable_slug = p.helpers.apply_filters_with(
        "editable_slug",
        &[
            HookArg::Value(Value::String(slug)),
            HookArg::Post(post.id.0),
        ],
    );
    if !info.hierarchical {
        is_sticky(p, post.id.0)?;
    }

    let date = post.date.local.as_str();
    let mut dates = BTreeMap::new();
    for (part, format) in [
        ("jj", "d"),
        ("mm", "m"),
        ("aa", "Y"),
        ("hh", "H"),
        ("mn", "i"),
        ("ss", "s"),
    ] {
        dates.insert(part, p.helpers.mysql2date(format, date, false));
    }

    let post_id = i64::try_from(post.id.0).unwrap_or(i64::MAX);
    let mut terms = BTreeMap::new();
    let mut tags = BTreeMap::new();
    for taxonomy in taxonomies {
        if is_empty(&taxonomy.state.show_in_quick_edit) {
            continue;
        }
        let name = taxonomy_name(taxonomy);
        if !is_empty(&taxonomy.state.hierarchical) {
            let ids = editing
                .object_term_ids(post_id, &name)
                .or_else(|_| checked(p, Err(internal(p))))?;
            terms.insert(name, ids);
        } else {
            let names = editing
                .terms_to_edit(post_id, &name)
                .or_else(|_| checked(p, Err(internal(p))))?;
            tags.insert(
                name,
                names.map(|n| n.replace(',', ", ")).unwrap_or_default(),
            );
        }
    }

    Ok(InlineData { dates, terms, tags })
}

/// `is_sticky( $post_id )`: whether the `sticky_posts` option lists the post, after the `is_sticky` filter. A failing
/// callback fails the request, as the reference calls it directly.
pub(crate) fn is_sticky(p: &ContentPorts, post_id: u64) -> Result<bool, AdminError> {
    let stickies = p
        .options
        .get_option("sticky_posts", None)
        .or_else(|_| checked(p, Err(internal(p))))?;
    let id = i64::try_from(post_id).unwrap_or(i64::MAX);
    let sticky = match stickies.read().as_ref() {
        HookValue::Array(items) => items.iter().any(|(_, v)| intval(v) == id),
        _ => false,
    };
    p.hooks
        .apply_filters("is_sticky", &[Value::Bool(sticky), Value::Int(id)])
        .map(|answer| truthy(&answer))
        .map_err(|failure| failed(p, failure))
}

/// `get_object_taxonomies( $post_type, 'objects' )` for a post type: the registered taxonomies whose `object_type`
/// names it, in registration order.
pub(crate) fn object_taxonomies(
    p: &ContentPorts,
    post_type: &str,
) -> Result<Vec<TaxonomyObject>, AdminError> {
    let taxonomies = require(&p.taxonomies, "terms")?;
    let all = taxonomies
        .taxonomies()
        .or_else(|_| checked(p, Err(internal(p))))?;
    Ok(all
        .into_iter()
        .filter(|taxonomy| object_types(&taxonomy.state.object_type).any(|t| t == post_type))
        .collect())
}

/// `(array) $taxonomy->object_type`, as strings.
fn object_types(object_type: &PhpValue) -> impl Iterator<Item = String> + '_ {
    let items: Vec<&PhpValue> = match object_type {
        PhpValue::Array(items) => items.iter().map(|(_, v)| v).collect(),
        PhpValue::Null => Vec::new(),
        other => vec![other],
    };
    items.into_iter().filter_map(|v| match v {
        PhpValue::Str(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    })
}

/// The taxonomy's name, as its registry key.
pub(crate) fn taxonomy_name(taxonomy: &TaxonomyObject) -> String {
    String::from_utf8_lossy(taxonomy.name.as_bytes()).into_owned()
}

/// `$taxonomy->cap->assign_terms`.
fn assign_terms(taxonomy: &TaxonomyObject) -> String {
    let caps = match &taxonomy.state.cap {
        PhpValue::Object { properties, .. } | PhpValue::Array(properties) => properties.as_slice(),
        _ => &[],
    };
    match get(caps, "assign_terms") {
        Some(PhpValue::Str(bytes)) => String::from_utf8_lossy(bytes).into_owned(),
        _ => "assign_terms".to_owned(),
    }
}

/// A taxonomy property as a hook argument: scalars as they are, arrays as lists or maps.
pub(crate) fn php_value(value: &PhpValue) -> Value {
    match value {
        PhpValue::Null => Value::Null,
        PhpValue::Bool(b) => Value::Bool(*b),
        PhpValue::Int(i) => Value::Int(*i),
        PhpValue::Float(f) => Value::Float(*f),
        PhpValue::Str(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
        PhpValue::Array(items)
        | PhpValue::Object {
            properties: items, ..
        } => {
            let is_list = items
                .iter()
                .enumerate()
                .all(|(i, (k, _))| matches!(k, PhpKey::Int(n) if *n == i as i64));
            if is_list && matches!(value, PhpValue::Array(_)) {
                Value::List(items.iter().map(|(_, v)| php_value(v)).collect())
            } else {
                Value::Map(
                    items
                        .iter()
                        .map(|(k, v)| {
                            let key = match k {
                                PhpKey::Int(n) => n.to_string(),
                                PhpKey::Str(s) => String::from_utf8_lossy(s).into_owned(),
                            };
                            (key, php_value(v))
                        })
                        .collect(),
                )
            }
        }
        _ => Value::Null,
    }
}

/// PHP's `intval()` of a hook value.
fn intval(value: &HookValue) -> i64 {
    match value.read().as_ref() {
        HookValue::Int(i) => *i,
        HookValue::Bool(b) => i64::from(*b),
        HookValue::Float(f) if f.is_finite() => *f as i64,
        HookValue::Str(s) => leading_int(s),
        _ => 0,
    }
}

/// The integer at the start of `s`, as PHP's `(int)` reads a string.
fn leading_int(s: &str) -> i64 {
    let s = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (sign, digits) = match s.as_bytes().first() {
        Some(b'-') => (-1, &s[1..]),
        Some(b'+') => (1, &s[1..]),
        _ => (1, s),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    digits[..end].parse::<i64>().map_or(0, |n| sign * n)
}

/// `array_key_exists( $name, $fields )`.
pub(crate) fn has(fields: &FormValues, name: &str) -> bool {
    fields.0.contains_key(name)
}

/// `$fields[ $name ] = $value`.
pub(crate) fn set(fields: &mut FormValues, name: &str, value: &str) {
    fields
        .0
        .insert(name.to_owned(), FormValue::Text(value.to_owned()));
}

/// `isset( $fields['tax_input'] ) && array_key_exists( $taxonomy, $fields['tax_input'] )`.
fn tax_input_has(fields: &FormValues, taxonomy: &str) -> bool {
    match fields.get("tax_input") {
        None => false,
        Some(FormValue::Map(map)) => map.contains_key(taxonomy),
        Some(FormValue::List(items)) => taxonomy
            .parse::<usize>()
            .is_ok_and(|i| i < items.len() && i.to_string() == taxonomy),
        // `form_values()` makes `tax_input` an array.
        Some(FormValue::Text(_)) => true,
    }
}

/// `$fields['tax_input'][ $taxonomy ] = $value`.
fn tax_input_set(fields: &mut FormValues, taxonomy: &str, value: FormValue) {
    let entry = fields
        .0
        .entry("tax_input".to_owned())
        .or_insert_with(|| FormValue::Map(IndexMap::new()));
    let mut map = match std::mem::replace(entry, FormValue::Map(IndexMap::new())) {
        FormValue::Map(map) => map,
        FormValue::List(items) => items
            .into_iter()
            .enumerate()
            .map(|(i, item)| (i.to_string(), item))
            .collect(),
        FormValue::Text(_) => IndexMap::new(),
    };
    map.insert(taxonomy.to_owned(), value);
    *entry = FormValue::Map(map);
}
