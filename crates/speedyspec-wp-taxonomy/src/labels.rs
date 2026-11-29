//! The taxonomy labels: `WP_Taxonomy::get_default_labels()` (class-wp-taxonomy.php L601-L650),
//! `_get_custom_object_labels()` (post.php) and `get_taxonomy_labels()` up to and after its filter
//! (taxonomy.php L721-L766), WordPress 7.2-RC2.

use speedyspec_php_serialize::semantics::{
    array_merge, get, is_empty, isset, set, to_array, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{TaxonomyState, Translator};

/// A default label for a flat taxonomy and for a hierarchical one; `None` is PHP's `null`.
pub type LabelPair = [Option<String>; 2];

/// `WP_Taxonomy::get_default_labels()`: the 28 labels in WordPress's order, each translated in the order WordPress
/// translates them (the four field descriptions first, then the array top to bottom).
///
/// The cache (`WP_Taxonomy::$default_labels`) is the caller's: in PHP it stays the class's static, so a plugin's
/// `reset_default_labels()` is seen.
pub fn default_labels(t: &dyn Translator) -> Vec<(&'static str, LabelPair)> {
    let tr = |text: &str| Some(t.translate(text, None));
    let tx = |text: &str, context: &str| Some(t.translate(text, Some(context)));
    let name_field = tr("The name is how it appears on your site.");
    let slug_field = tr(
        "The &#8220;slug&#8221; is the URL-friendly version of the name. It is usually all lowercase and contains only letters, numbers, and hyphens.",
    );
    let parent_field = tr(
        "Assign a parent term to create a hierarchy. The term Jazz, for example, would be the parent of Bebop and Big Band.",
    );
    let desc_field =
        tr("The description is not prominent by default; however, some themes may show it.");
    vec![
        (
            "name",
            [
                tx("Tags", "taxonomy general name"),
                tx("Categories", "taxonomy general name"),
            ],
        ),
        (
            "singular_name",
            [
                tx("Tag", "taxonomy singular name"),
                tx("Category", "taxonomy singular name"),
            ],
        ),
        ("search_items", [tr("Search Tags"), tr("Search Categories")]),
        ("popular_items", [tr("Popular Tags"), None]),
        ("all_items", [tr("All Tags"), tr("All Categories")]),
        ("parent_item", [None, tr("Parent Category")]),
        ("parent_item_colon", [None, tr("Parent Category:")]),
        ("name_field_description", [name_field.clone(), name_field]),
        ("slug_field_description", [slug_field.clone(), slug_field]),
        ("parent_field_description", [None, parent_field]),
        ("desc_field_description", [desc_field.clone(), desc_field]),
        ("edit_item", [tr("Edit Tag"), tr("Edit Category")]),
        ("view_item", [tr("View Tag"), tr("View Category")]),
        ("update_item", [tr("Update Tag"), tr("Update Category")]),
        ("add_new_item", [tr("Add Tag"), tr("Add Category")]),
        (
            "new_item_name",
            [tr("New Tag Name"), tr("New Category Name")],
        ),
        (
            "separate_items_with_commas",
            [tr("Separate tags with commas"), None],
        ),
        ("add_or_remove_items", [tr("Add or remove tags"), None]),
        (
            "choose_from_most_used",
            [tr("Choose from the most used tags"), None],
        ),
        (
            "not_found",
            [tr("No tags found."), tr("No categories found.")],
        ),
        ("no_terms", [tr("No tags"), tr("No categories")]),
        ("filter_by_item", [None, tr("Filter by category")]),
        (
            "items_list_navigation",
            [tr("Tags list navigation"), tr("Categories list navigation")],
        ),
        ("items_list", [tr("Tags list"), tr("Categories list")]),
        (
            "most_used",
            [tx("Most Used", "tags"), tx("Most Used", "categories")],
        ),
        (
            "back_to_items",
            [tr("&larr; Go to Tags"), tr("&larr; Go to Categories")],
        ),
        (
            "item_link",
            [
                tx("Tag Link", "navigation link block title"),
                tx("Category Link", "navigation link block title"),
            ],
        ),
        (
            "item_link_description",
            [
                tx("A link to a tag.", "navigation link block description"),
                tx("A link to a category.", "navigation link block description"),
            ],
        ),
    ]
}

fn text(value: &Option<String>) -> PhpValue {
    match value {
        Some(t) => PhpValue::Str(t.as_bytes().to_vec()),
        None => PhpValue::Null,
    }
}

/// `(object) $array`.
fn object(items: Vec<(PhpKey, PhpValue)>) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".into(),
        properties: items,
    }
}

/// PHP's truth of a value: `! empty()`, and every object is true.
pub(crate) fn truthy(value: &PhpValue) -> bool {
    matches!(
        value,
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }
    ) || !is_empty(value)
}

/// `_get_custom_object_labels( $tax, $defaults )` (post.php, 7.2-RC2): the object's labels filled in from its
/// `label`, `name` and one another, then merged over the defaults its `hierarchical` picks. Like WordPress, it
/// leaves `state.labels` an object of the filled-in labels, and answers the merged labels as a new object.
pub fn custom_object_labels(state: &mut TaxonomyState, defaults: &[(&str, LabelPair)]) -> PhpValue {
    let mut labels = to_array(state.labels.clone());
    if state.label != PhpValue::Null && is_empty(get(&labels, "name").unwrap_or(&PhpValue::Null)) {
        set(&mut labels, "name", state.label.clone());
    }
    let copy = |labels: &mut Vec<(PhpKey, PhpValue)>, to: &str, from: &str| {
        if isset(labels, to).is_none()
            && let Some(value) = isset(labels, from).cloned()
        {
            set(labels, to, value);
        }
    };
    copy(&mut labels, "singular_name", "name");
    if isset(&labels, "name_admin_bar").is_none() {
        let fallback = isset(&labels, "singular_name")
            .cloned()
            .unwrap_or_else(|| state.name.clone());
        set(&mut labels, "name_admin_bar", fallback);
    }
    copy(&mut labels, "menu_name", "name");
    copy(&mut labels, "all_items", "menu_name");
    copy(&mut labels, "archives", "all_items");
    let pick = usize::from(truthy(&state.hierarchical));
    let defaults: Vec<(PhpKey, PhpValue)> = defaults
        .iter()
        .map(|(key, pair)| (PhpKey::Str(key.as_bytes().to_vec()), text(&pair[pick])))
        .collect();
    let merged = array_merge(defaults, labels.clone());
    state.labels = object(labels);
    object(merged)
}

/// What `get_taxonomy_labels()` hands its `taxonomy_labels_{$taxonomy}` filter.
#[derive(Debug, Clone, PartialEq)]
pub struct LabelSteps {
    /// The labels before the filter: the filter's argument, and the defaults the filtered labels are merged over.
    pub defaults: PhpValue,
}

/// `get_taxonomy_labels( $tax )` up to its filter: the `helps` and `no_tagcloud` fallbacks, the custom labels over
/// the defaults (with `menu_name` defaulting to `name`), and the `template_name` WordPress adds. `state.labels` is
/// left as WordPress leaves the taxonomy's, an object.
pub fn taxonomy_labels(
    state: &mut TaxonomyState,
    defaults: &[(&str, LabelPair)],
    t: &dyn Translator,
) -> LabelSteps {
    let mut labels = to_array(state.labels.clone());
    let legacy = [
        ("helps", "separate_items_with_commas"),
        ("no_tagcloud", "not_found"),
    ];
    for (old, label) in legacy {
        if let Some(value) = state
            .get(old.as_bytes())
            .filter(|v| **v != PhpValue::Null)
            .cloned()
            && is_empty(get(&labels, label).unwrap_or(&PhpValue::Null))
        {
            set(&mut labels, label, value);
        }
    }
    state.labels = PhpValue::Array(labels);
    let mut defaults = defaults.to_vec();
    if let Some((_, name)) = defaults.iter().find(|(key, _)| *key == "name").cloned() {
        defaults.push(("menu_name", name));
    }
    let mut merged = custom_object_labels(state, &defaults);
    let has_template = match &state.labels {
        PhpValue::Object { properties, .. } => isset(properties, "template_name").is_some(),
        _ => false,
    };
    if let PhpValue::Object { properties, .. } = &mut merged
        && !has_template
        && let Some(singular) = isset(properties, "singular_name").cloned()
    {
        let format = t.translate("%s Archives", Some("taxonomy template name"));
        let template = sprintf_s(format.as_bytes(), &to_php_string(&singular));
        set(properties, "template_name", PhpValue::Str(template));
    }
    LabelSteps { defaults: merged }
}

/// `sprintf( $format, $text )` for a format with one `%s` (and `%%`).
fn sprintf_s(format: &[u8], text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(format.len() + text.len());
    let mut used = false;
    let mut i = 0;
    while i < format.len() {
        match (format[i], format.get(i + 1)) {
            (b'%', Some(b'%')) => {
                out.push(b'%');
                i += 2;
            }
            (b'%', Some(b's')) if !used => {
                out.extend_from_slice(text);
                used = true;
                i += 2;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    out
}

/// `(object) array_merge( (array) $default_labels, (array) $labels )`: the filtered labels over the defaults, so
/// every default is kept (taxonomy.php L765).
pub fn merge_filtered_labels(defaults: &PhpValue, filtered: &PhpValue) -> PhpValue {
    object(array_merge(
        to_array(defaults.clone()),
        to_array(filtered.clone()),
    ))
}
