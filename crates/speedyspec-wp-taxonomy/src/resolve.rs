//! `WP_Taxonomy::set_props()`'s argument resolution (class-wp-taxonomy.php L311-L486, WordPress 7.2-RC2), from the
//! merge with the defaults through the property loop. The labels step that follows is [`crate::taxonomy_labels`].

use speedyspec_php_serialize::semantics::{
    array_merge, get, is_empty, loose_eq, set, to_array, to_php_string, unset,
};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::{Formatting, TaxonomyError, TaxonomyState};

use crate::labels::truthy;

/// What `set_props()` asks about the request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResolveContext {
    /// `is_admin()`.
    pub is_admin: bool,
    /// `get_option( 'permalink_structure' )` is truthy.
    pub permalink_structure: bool,
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn at<'a>(items: &'a [(PhpKey, PhpValue)], name: &str) -> &'a PhpValue {
    get(items, name).unwrap_or(&PhpValue::Null)
}

/// `$args[ $name ] ??= $args[ $from ]`.
fn default_to(items: &mut Vec<(PhpKey, PhpValue)>, name: &str, from: &str) {
    if *at(items, name) == PhpValue::Null {
        let value = at(items, from).clone();
        set(items, name, value);
    }
}

/// `array_unique( (array) $object_type )`: the first of each value by its string form, keys kept.
fn unique_types(object_type: &PhpValue) -> PhpValue {
    let mut seen: Vec<Vec<u8>> = Vec::new();
    let mut out = Vec::new();
    for (key, value) in to_array(object_type.clone()) {
        let text = to_php_string(&value);
        if !seen.contains(&text) {
            seen.push(text);
            out.push((key, value));
        }
    }
    PhpValue::Array(out)
}

/// `set_props()`' default term: a string becomes `array( 'name' => … )`, then `wp_parse_args()` gives it `name`,
/// `slug` and `description`, empty (class-wp-taxonomy.php L466-L479).
pub fn normalize_default_term(value: &PhpValue) -> PhpValue {
    let given = match value {
        PhpValue::Array(items) => items.clone(),
        other => vec![(PhpKey::Str(b"name".to_vec()), other.clone())],
    };
    let defaults = vec![
        (PhpKey::Str(b"name".to_vec()), s("")),
        (PhpKey::Str(b"slug".to_vec()), s("")),
        (PhpKey::Str(b"description".to_vec()), s("")),
    ];
    PhpValue::Array(array_merge(defaults, given))
}

/// `set_props( $object_type, $args )` after `wp_parse_args()` and the two `register_*taxonomy_args` filters: `args`
/// merged over WordPress's defaults, every derived default, and each argument assigned to a fresh object in order
/// (an argument the class does not declare becomes a dynamic property). `name` is `$this->name` as given. The
/// labels and `label` are left for the labels step.
///
/// A `rewrite` that is not `false` is parsed with `wp_parse_args()` through `f` (PHP's `parse_str()` for `true` or a
/// string); a `capabilities` that is not an array is `array_merge()`'s `TypeError`, as [`TaxonomyError::Type`].
pub fn resolve_taxonomy(
    name: &PhpValue,
    object_type: &PhpValue,
    args: Vec<(PhpKey, PhpValue)>,
    ctx: &ResolveContext,
    f: &dyn Formatting,
) -> Result<TaxonomyState, TaxonomyError> {
    let yes = || PhpValue::Bool(true);
    let no = || PhpValue::Bool(false);
    let defaults: Vec<(PhpKey, PhpValue)> = [
        ("labels", PhpValue::Array(Vec::new())),
        ("description", s("")),
        ("public", yes()),
        ("publicly_queryable", PhpValue::Null),
        ("hierarchical", no()),
        ("show_ui", PhpValue::Null),
        ("show_in_menu", PhpValue::Null),
        ("show_in_nav_menus", PhpValue::Null),
        ("show_tagcloud", PhpValue::Null),
        ("show_in_quick_edit", PhpValue::Null),
        ("show_admin_column", no()),
        ("meta_box_cb", PhpValue::Null),
        ("meta_box_sanitize_cb", PhpValue::Null),
        ("capabilities", PhpValue::Array(Vec::new())),
        ("rewrite", yes()),
        ("query_var", name.clone()),
        ("update_count_callback", s("")),
        ("show_in_rest", no()),
        ("rest_base", no()),
        ("rest_namespace", no()),
        ("rest_controller_class", no()),
        ("default_term", PhpValue::Null),
        ("sort", PhpValue::Null),
        ("args", PhpValue::Null),
        ("_builtin", no()),
    ]
    .into_iter()
    .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
    .collect();
    let mut a = array_merge(defaults, args);

    default_to(&mut a, "publicly_queryable", "public");

    let query_var = at(&a, "query_var").clone();
    let query_var = if query_var != no() && (ctx.is_admin || *at(&a, "publicly_queryable") != no())
    {
        if query_var == yes() {
            name.clone()
        } else {
            PhpValue::Str(f.sanitize_title_with_dashes(&to_php_string(&query_var)))
        }
    } else {
        no()
    };
    set(&mut a, "query_var", query_var);

    let rewrite = at(&a, "rewrite").clone();
    if rewrite != no() && (ctx.is_admin || ctx.permalink_structure) {
        let base = vec![
            (PhpKey::Str(b"with_front".to_vec()), yes()),
            (PhpKey::Str(b"hierarchical".to_vec()), no()),
            (PhpKey::Str(b"ep_mask".to_vec()), PhpValue::Int(0)),
        ];
        let mut rewrite = array_merge(base, f.parse_args(&rewrite)?);
        if is_empty(at(&rewrite, "slug")) {
            set(
                &mut rewrite,
                "slug",
                PhpValue::Str(f.sanitize_title_with_dashes(&to_php_string(name))),
            );
        }
        set(&mut a, "rewrite", PhpValue::Array(rewrite));
    }

    default_to(&mut a, "show_ui", "public");
    if *at(&a, "show_in_menu") == PhpValue::Null || !truthy(at(&a, "show_ui")) {
        let show_ui = at(&a, "show_ui").clone();
        set(&mut a, "show_in_menu", show_ui);
    }
    default_to(&mut a, "show_in_nav_menus", "public");
    default_to(&mut a, "show_tagcloud", "show_ui");
    default_to(&mut a, "show_in_quick_edit", "show_ui");

    if *at(&a, "rest_namespace") == no() && !is_empty(at(&a, "show_in_rest")) {
        set(&mut a, "rest_namespace", s("wp/v2"));
    }

    let default_caps = ["manage_terms", "edit_terms", "delete_terms"]
        .into_iter()
        .map(|k| (PhpKey::Str(k.as_bytes().to_vec()), s("manage_categories")))
        .chain([(PhpKey::Str(b"assign_terms".to_vec()), s("edit_posts"))])
        .collect();
    let capabilities = match at(&a, "capabilities") {
        PhpValue::Array(items) => items.clone(),
        other => {
            return Err(TaxonomyError::Type(format!(
                "array_merge(): Argument #2 must be of type array, {} given",
                type_name(other)
            )));
        }
    };
    set(
        &mut a,
        "cap",
        PhpValue::Object {
            class: "stdClass".into(),
            properties: array_merge(default_caps, capabilities),
        },
    );
    unset(&mut a, "capabilities");
    set(&mut a, "object_type", unique_types(object_type));

    if *at(&a, "meta_box_cb") == PhpValue::Null {
        let cb = if truthy(at(&a, "hierarchical")) {
            "post_categories_meta_box"
        } else {
            "post_tags_meta_box"
        };
        set(&mut a, "meta_box_cb", s(cb));
    }
    set(&mut a, "name", name.clone());
    if *at(&a, "meta_box_sanitize_cb") == PhpValue::Null {
        let checkboxes = loose_eq(at(&a, "meta_box_cb"), &s("post_categories_meta_box"));
        let cb = if checkboxes {
            "taxonomy_meta_box_sanitize_cb_checkboxes"
        } else {
            "taxonomy_meta_box_sanitize_cb_input"
        };
        set(&mut a, "meta_box_sanitize_cb", s(cb));
    }
    if !is_empty(at(&a, "default_term")) {
        let term = normalize_default_term(at(&a, "default_term"));
        set(&mut a, "default_term", term);
    }

    let mut state = TaxonomyState {
        name: name.clone(),
        ..TaxonomyState::default()
    };
    for (key, value) in a {
        match key {
            PhpKey::Str(prop) => state.set(&prop, value),
            PhpKey::Int(_) => match state.dynamic.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = value,
                None => state.dynamic.push((key, value)),
            },
        }
    }
    Ok(state)
}

/// PHP's name for a value's type, as a `TypeError` gives it.
fn type_name(value: &PhpValue) -> String {
    match value {
        PhpValue::Null => "null".into(),
        PhpValue::Bool(_) => "bool".into(),
        PhpValue::Int(_) => "int".into(),
        PhpValue::Float(_) => "float".into(),
        PhpValue::Str(_) => "string".into(),
        PhpValue::Array(_) => "array".into(),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => class.clone(),
        PhpValue::Ref(_) | PhpValue::ObjectRef(_) => "mixed".into(),
    }
}

/// `get_rest_controller()`' class choice (class-wp-taxonomy.php L568-L575): `None` when `! show_in_rest`, else the
/// taxonomy's `rest_controller_class` or `WP_REST_Terms_Controller`.
pub fn rest_controller_class(state: &TaxonomyState) -> Option<Vec<u8>> {
    if !truthy(&state.show_in_rest) {
        return None;
    }
    Some(if truthy(&state.rest_controller_class) {
        to_php_string(&state.rest_controller_class)
    } else {
        b"WP_REST_Terms_Controller".to_vec()
    })
}
