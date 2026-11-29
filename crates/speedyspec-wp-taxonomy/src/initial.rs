//! `create_initial_taxonomies()`' eight registrations (taxonomy.php L25-L270, WordPress 7.2-RC2), as values.

use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy_contracts::Translator;

/// `EP_CATEGORIES`.
const EP_CATEGORIES: i64 = 512;
/// `EP_TAGS`.
const EP_TAGS: i64 = 1024;

/// What `create_initial_taxonomies()` reads before it registers, gathered by the caller as WordPress reads it:
/// `did_action( 'init' )` first, and only when it is true the `post_format_rewrite_base` filter (given `'type'`),
/// `get_option( 'category_base' )`, `get_option( 'tag_base' )` and `$wp_rewrite->using_index_permalinks()`;
/// `current_theme_supports( 'post-formats' )` for `post_format`.
#[derive(Debug, Clone, PartialEq)]
pub struct InitialContext {
    /// `did_action( 'init' )` is not zero.
    pub did_init: bool,
    /// The filtered `post_format_rewrite_base`.
    pub post_format_base: PhpValue,
    /// `get_option( 'category_base' )`.
    pub category_base: PhpValue,
    /// `get_option( 'tag_base' )`.
    pub tag_base: PhpValue,
    /// `$wp_rewrite->using_index_permalinks()`.
    pub using_index_permalinks: bool,
    /// `current_theme_supports( 'post-formats' )`.
    pub theme_supports_post_formats: bool,
}

/// One `register_taxonomy( $name, $object_type, $args )` call.
#[derive(Debug, Clone, PartialEq)]
pub struct InitialCall {
    /// The taxonomy.
    pub name: &'static str,
    /// Its object types.
    pub object_type: PhpValue,
    /// Its args, in WordPress's order.
    pub args: Vec<(PhpKey, PhpValue)>,
}

fn s(text: &str) -> PhpValue {
    PhpValue::Str(text.as_bytes().to_vec())
}

fn b(v: bool) -> PhpValue {
    PhpValue::Bool(v)
}

fn items(pairs: Vec<(&str, PhpValue)>) -> Vec<(PhpKey, PhpValue)> {
    pairs
        .into_iter()
        .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
        .collect()
}

fn arr(pairs: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Array(items(pairs))
}

fn types(names: &[&str]) -> PhpValue {
    PhpValue::Array(
        names
            .iter()
            .enumerate()
            .map(|(i, n)| (PhpKey::Int(i as i64), s(n)))
            .collect(),
    )
}

fn caps(manage: &str, edit: &str, delete: &str, assign: &str) -> PhpValue {
    arr(vec![
        ("manage_terms", s(manage)),
        ("edit_terms", s(edit)),
        ("delete_terms", s(delete)),
        ("assign_terms", s(assign)),
    ])
}

/// The eight calls, in order: `category`, `post_tag`, `nav_menu`, `link_category`, `post_format`, `wp_theme`,
/// `wp_template_part_area` and `wp_pattern_category`. Labels are translated as they are built.
pub fn initial_calls(ctx: &InitialContext, t: &dyn Translator) -> Vec<InitialCall> {
    let tr = |text: &str| s(&t.translate(text, None));
    let tx = |text: &str, context: &str| s(&t.translate(text, Some(context)));
    let base_rewrite = |hierarchical: bool, base: &PhpValue, default: &str, ep: i64| {
        let set = !is_empty(base);
        arr(vec![
            ("hierarchical", b(hierarchical)),
            ("slug", if set { base.clone() } else { s(default) }),
            ("with_front", b(!set || ctx.using_index_permalinks)),
            ("ep_mask", PhpValue::Int(ep)),
        ])
    };
    let (category_rewrite, tag_rewrite, format_rewrite) = if ctx.did_init {
        (
            base_rewrite(true, &ctx.category_base, "category", EP_CATEGORIES),
            base_rewrite(false, &ctx.tag_base, "tag", EP_TAGS),
            if is_empty(&ctx.post_format_base) {
                b(false)
            } else {
                arr(vec![("slug", ctx.post_format_base.clone())])
            },
        )
    } else {
        (b(false), b(false), b(false))
    };
    vec![
        InitialCall {
            name: "category",
            object_type: s("post"),
            args: items(vec![
                ("hierarchical", b(true)),
                ("query_var", s("category_name")),
                ("rewrite", category_rewrite),
                ("public", b(true)),
                ("show_ui", b(true)),
                ("show_admin_column", b(true)),
                ("_builtin", b(true)),
                (
                    "capabilities",
                    caps(
                        "manage_categories",
                        "edit_categories",
                        "delete_categories",
                        "assign_categories",
                    ),
                ),
                ("show_in_rest", b(true)),
                ("rest_base", s("categories")),
                ("rest_controller_class", s("WP_REST_Terms_Controller")),
            ]),
        },
        InitialCall {
            name: "post_tag",
            object_type: s("post"),
            args: items(vec![
                ("hierarchical", b(false)),
                ("query_var", s("tag")),
                ("rewrite", tag_rewrite),
                ("public", b(true)),
                ("show_ui", b(true)),
                ("show_admin_column", b(true)),
                ("_builtin", b(true)),
                (
                    "capabilities",
                    caps(
                        "manage_post_tags",
                        "edit_post_tags",
                        "delete_post_tags",
                        "assign_post_tags",
                    ),
                ),
                ("show_in_rest", b(true)),
                ("rest_base", s("tags")),
                ("rest_controller_class", s("WP_REST_Terms_Controller")),
            ]),
        },
        InitialCall {
            name: "nav_menu",
            object_type: s("nav_menu_item"),
            args: items(vec![
                ("public", b(false)),
                ("hierarchical", b(false)),
                (
                    "labels",
                    arr(vec![
                        ("name", tr("Navigation Menus")),
                        ("singular_name", tr("Navigation Menu")),
                    ]),
                ),
                ("query_var", b(false)),
                ("rewrite", b(false)),
                ("show_ui", b(false)),
                ("_builtin", b(true)),
                ("show_in_nav_menus", b(false)),
                (
                    "capabilities",
                    caps(
                        "edit_theme_options",
                        "edit_theme_options",
                        "edit_theme_options",
                        "edit_theme_options",
                    ),
                ),
                ("show_in_rest", b(true)),
                ("rest_base", s("menus")),
                ("rest_controller_class", s("WP_REST_Menus_Controller")),
            ]),
        },
        InitialCall {
            name: "link_category",
            object_type: s("link"),
            args: items(vec![
                ("hierarchical", b(false)),
                (
                    "labels",
                    arr(vec![
                        ("name", tr("Link Categories")),
                        ("singular_name", tr("Link Category")),
                        ("search_items", tr("Search Link Categories")),
                        ("popular_items", PhpValue::Null),
                        ("all_items", tr("All Link Categories")),
                        ("edit_item", tr("Edit Link Category")),
                        ("update_item", tr("Update Link Category")),
                        ("add_new_item", tr("Add Link Category")),
                        ("new_item_name", tr("New Link Category Name")),
                        ("separate_items_with_commas", PhpValue::Null),
                        ("add_or_remove_items", PhpValue::Null),
                        ("choose_from_most_used", PhpValue::Null),
                        ("back_to_items", tr("&larr; Go to Link Categories")),
                    ]),
                ),
                (
                    "capabilities",
                    caps(
                        "manage_links",
                        "manage_links",
                        "manage_links",
                        "manage_links",
                    ),
                ),
                ("query_var", b(false)),
                ("rewrite", b(false)),
                ("public", b(false)),
                ("show_ui", b(true)),
                ("_builtin", b(true)),
            ]),
        },
        InitialCall {
            name: "post_format",
            object_type: s("post"),
            args: items(vec![
                ("public", b(true)),
                ("hierarchical", b(false)),
                (
                    "labels",
                    arr(vec![
                        ("name", tx("Formats", "post format")),
                        ("singular_name", tx("Format", "post format")),
                    ]),
                ),
                ("query_var", b(true)),
                ("rewrite", format_rewrite),
                ("show_ui", b(false)),
                ("_builtin", b(true)),
                ("show_in_nav_menus", b(ctx.theme_supports_post_formats)),
            ]),
        },
        InitialCall {
            name: "wp_theme",
            object_type: types(&["wp_template", "wp_template_part", "wp_global_styles"]),
            args: hidden(arr(vec![
                ("name", tr("Themes")),
                ("singular_name", tr("Theme")),
            ])),
        },
        InitialCall {
            name: "wp_template_part_area",
            object_type: types(&["wp_template_part"]),
            args: hidden(arr(vec![
                ("name", tr("Template Part Areas")),
                ("singular_name", tr("Template Part Area")),
            ])),
        },
        InitialCall {
            name: "wp_pattern_category",
            object_type: types(&["wp_block"]),
            args: items(vec![
                ("public", b(false)),
                ("publicly_queryable", b(false)),
                ("hierarchical", b(false)),
                (
                    "labels",
                    arr(vec![
                        ("name", tx("Pattern Categories", "taxonomy general name")),
                        (
                            "singular_name",
                            tx("Pattern Category", "taxonomy singular name"),
                        ),
                        ("add_new_item", tr("Add Category")),
                        (
                            "add_or_remove_items",
                            tr("Add or remove pattern categories"),
                        ),
                        ("back_to_items", tr("&larr; Go to Pattern Categories")),
                        (
                            "choose_from_most_used",
                            tr("Choose from the most used pattern categories"),
                        ),
                        ("edit_item", tr("Edit Pattern Category")),
                        ("item_link", tr("Pattern Category Link")),
                        ("item_link_description", tr("A link to a pattern category.")),
                        ("items_list", tr("Pattern Categories list")),
                        (
                            "items_list_navigation",
                            tr("Pattern Categories list navigation"),
                        ),
                        ("new_item_name", tr("New Pattern Category Name")),
                        ("no_terms", tr("No pattern categories")),
                        ("not_found", tr("No pattern categories found.")),
                        ("popular_items", tr("Popular Pattern Categories")),
                        ("search_items", tr("Search Pattern Categories")),
                        (
                            "separate_items_with_commas",
                            tr("Separate pattern categories with commas"),
                        ),
                        ("update_item", tr("Update Pattern Category")),
                        ("view_item", tr("View Pattern Category")),
                    ]),
                ),
                ("query_var", b(false)),
                ("rewrite", b(false)),
                ("show_ui", b(true)),
                ("_builtin", b(true)),
                ("show_in_nav_menus", b(false)),
                ("show_in_rest", b(true)),
                ("show_admin_column", b(true)),
                ("show_tagcloud", b(false)),
            ]),
        },
    ]
}

/// The args of `wp_theme` and `wp_template_part_area`: private, built in, out of every screen.
fn hidden(labels: PhpValue) -> Vec<(PhpKey, PhpValue)> {
    items(vec![
        ("public", b(false)),
        ("hierarchical", b(false)),
        ("labels", labels),
        ("query_var", b(false)),
        ("rewrite", b(false)),
        ("show_ui", b(false)),
        ("_builtin", b(true)),
        ("show_in_nav_menus", b(false)),
        ("show_in_rest", b(false)),
    ])
}
