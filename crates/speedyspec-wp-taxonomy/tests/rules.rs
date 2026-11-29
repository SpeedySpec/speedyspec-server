//! `WP_Taxonomy`'s rules, case by case (class-wp-taxonomy.php and taxonomy.php, WordPress 7.2-RC2).

mod support;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_taxonomy::{
    NAME_LENGTH_VERSION, ResolveContext, add_rewrite_steps, check_name, default_labels,
    merge_filtered_labels, normalize_default_term, remove_rewrite_steps, resolve_taxonomy,
    rest_controller_class, taxonomy_labels,
};
use speedyspec_wp_taxonomy_contracts::{TaxonomyError, TaxonomyState, TermError};
use support::{TableFormatting, Untranslated, arr, at, list, pairs, s};

const OUTSIDE: ResolveContext = ResolveContext {
    is_admin: false,
    permalink_structure: false,
};
const ADMIN: ResolveContext = ResolveContext {
    is_admin: true,
    permalink_structure: false,
};
const PERMALINKS: ResolveContext = ResolveContext {
    is_admin: false,
    permalink_structure: true,
};

fn resolve(args: Vec<(&str, PhpValue)>, ctx: &ResolveContext) -> TaxonomyState {
    resolve_taxonomy(
        &s("genre"),
        &s("post"),
        pairs(args),
        ctx,
        &TableFormatting::default(),
    )
    .expect("resolves")
}

/// The whole of set_props(): the rules, then the labels with no filter.
fn props(args: Vec<(&str, PhpValue)>) -> TaxonomyState {
    let t = Untranslated::default();
    let mut state = resolve(args, &OUTSIDE);
    let defaults = default_labels(&t);
    let steps = taxonomy_labels(&mut state, &defaults, &t);
    state.labels = merge_filtered_labels(&steps.defaults, &steps.defaults);
    state
}

fn label(state: &TaxonomyState, name: &str) -> PhpValue {
    match &state.labels {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
            .map(|(_, v)| v.clone())
            .unwrap_or(PhpValue::Null),
        other => panic!("labels are not an object: {other:?}"),
    }
}

fn yes() -> PhpValue {
    PhpValue::Bool(true)
}

fn no() -> PhpValue {
    PhpValue::Bool(false)
}

#[test]
fn query_var_rules() {
    assert_eq!(resolve(vec![], &OUTSIDE).query_var, s("genre"));
    assert_eq!(
        resolve(vec![("query_var", yes())], &OUTSIDE).query_var,
        s("genre")
    );
    assert_eq!(
        resolve(vec![("query_var", s("My Var"))], &OUTSIDE).query_var,
        s("my-var")
    );
    assert_eq!(resolve(vec![("query_var", no())], &OUTSIDE).query_var, no());
    let private = vec![("query_var", s("x")), ("publicly_queryable", no())];
    assert_eq!(resolve(private.clone(), &OUTSIDE).query_var, no());
    assert_eq!(resolve(private, &ADMIN).query_var, s("x"));
    let f = TableFormatting::default();
    resolve_taxonomy(
        &s("genre"),
        &s("post"),
        pairs(vec![("query_var", s("My Var"))]),
        &OUTSIDE,
        &f,
    )
    .unwrap();
    assert_eq!(*f.calls.borrow(), vec![b"My Var".to_vec()]);
}

#[test]
fn rewrite_rules() {
    assert_eq!(resolve(vec![("rewrite", yes())], &OUTSIDE).rewrite, yes());
    assert_eq!(resolve(vec![("rewrite", no())], &PERMALINKS).rewrite, no());
    assert_eq!(
        resolve(vec![("rewrite", yes())], &PERMALINKS).rewrite,
        arr(vec![
            ("with_front", yes()),
            ("hierarchical", no()),
            ("ep_mask", PhpValue::Int(0)),
            ("0", s("")),
            ("slug", s("genre")),
        ])
    );
    assert_eq!(
        resolve(vec![("rewrite", arr(vec![("slug", s("kinds"))]))], &ADMIN).rewrite,
        arr(vec![
            ("with_front", yes()),
            ("hierarchical", no()),
            ("ep_mask", PhpValue::Int(0)),
            ("slug", s("kinds")),
        ])
    );
}

#[test]
fn show_in_menu_follows_show_ui() {
    let off = resolve(vec![("show_ui", no()), ("show_in_menu", yes())], &OUTSIDE);
    assert_eq!(off.show_in_menu, no());
    assert_eq!(off.show_tagcloud, no());
    assert_eq!(off.show_in_quick_edit, no());
    let menu = resolve(vec![("show_in_menu", s("edit.php"))], &OUTSIDE);
    assert_eq!(menu.show_in_menu, s("edit.php"));
    let private = resolve(vec![("public", no())], &OUTSIDE);
    assert_eq!(private.publicly_queryable, no());
    assert_eq!(private.show_ui, no());
    assert_eq!(private.show_in_nav_menus, no());
}

#[test]
fn rest_namespace_defaults_only_under_show_in_rest() {
    assert_eq!(resolve(vec![], &OUTSIDE).rest_namespace, no());
    assert_eq!(
        resolve(vec![("show_in_rest", yes())], &OUTSIDE).rest_namespace,
        s("wp/v2")
    );
    assert_eq!(
        resolve(
            vec![("show_in_rest", yes()), ("rest_namespace", s("my/v1"))],
            &OUTSIDE
        )
        .rest_namespace,
        s("my/v1")
    );
}

#[test]
fn cap_merges_capabilities() {
    let state = resolve(
        vec![(
            "capabilities",
            arr(vec![("manage_terms", s("manage_genres")), ("x", s("y"))]),
        )],
        &OUTSIDE,
    );
    assert_eq!(
        state.cap,
        PhpValue::Object {
            class: "stdClass".into(),
            properties: pairs(vec![
                ("manage_terms", s("manage_genres")),
                ("edit_terms", s("manage_categories")),
                ("delete_terms", s("manage_categories")),
                ("assign_terms", s("edit_posts")),
                ("x", s("y")),
            ]),
        }
    );
    assert_eq!(state.get(b"capabilities"), None);
}

#[test]
fn meta_box_callbacks() {
    let flat = resolve(vec![], &OUTSIDE);
    assert_eq!(flat.meta_box_cb, s("post_tags_meta_box"));
    assert_eq!(
        flat.meta_box_sanitize_cb,
        s("taxonomy_meta_box_sanitize_cb_input")
    );
    let tree = resolve(vec![("hierarchical", yes())], &OUTSIDE);
    assert_eq!(tree.meta_box_cb, s("post_categories_meta_box"));
    assert_eq!(
        tree.meta_box_sanitize_cb,
        s("taxonomy_meta_box_sanitize_cb_checkboxes")
    );
    let custom = resolve(vec![("meta_box_cb", s("my_box"))], &OUTSIDE);
    assert_eq!(
        custom.meta_box_sanitize_cb,
        s("taxonomy_meta_box_sanitize_cb_input")
    );
    let none = resolve(vec![("meta_box_cb", no())], &OUTSIDE);
    assert_eq!(none.meta_box_cb, no());
}

#[test]
fn default_term_string_and_array() {
    let full = |n: &str, slug: &str, d: &str| {
        arr(vec![
            ("name", s(n)),
            ("slug", s(slug)),
            ("description", s(d)),
        ])
    };
    assert_eq!(
        normalize_default_term(&s("Fiction")),
        full("Fiction", "", "")
    );
    assert_eq!(
        normalize_default_term(&arr(vec![("slug", s("x"))])),
        full("", "x", "")
    );
    assert_eq!(
        resolve(vec![("default_term", s("Fiction"))], &OUTSIDE).default_term,
        full("Fiction", "", "")
    );
    assert_eq!(
        resolve(vec![("default_term", s(""))], &OUTSIDE).default_term,
        s("")
    );
}

#[test]
fn unknown_args_become_dynamic_in_order() {
    let state = resolve(
        vec![
            ("zeta", PhpValue::Int(1)),
            ("alpha", list(vec![PhpValue::Int(2)])),
        ],
        &OUTSIDE,
    );
    assert_eq!(
        state.dynamic,
        pairs(vec![
            ("zeta", PhpValue::Int(1)),
            ("alpha", list(vec![PhpValue::Int(2)]))
        ])
    );
    assert_eq!(state.name, s("genre"));
    assert_eq!(state.object_type, list(vec![s("post")]));
}

#[test]
fn object_types_are_unique() {
    let state = resolve_taxonomy(
        &s("genre"),
        &list(vec![s("post"), s("page"), s("post")]),
        Vec::new(),
        &OUTSIDE,
        &TableFormatting::default(),
    )
    .unwrap();
    assert_eq!(state.object_type, list(vec![s("post"), s("page")]));
}

#[test]
fn name_checks() {
    let bad = Some(TermError::TaxonomyLengthInvalid);
    assert_eq!(check_name(&s("")).unwrap(), bad);
    assert_eq!(check_name(&s("0")).unwrap(), bad);
    assert_eq!(check_name(&s(&"a".repeat(32))).unwrap(), None);
    assert_eq!(check_name(&s(&"a".repeat(33))).unwrap(), bad);
    assert_eq!(check_name(&s(&"€".repeat(11))).unwrap(), bad);
    assert_eq!(check_name(&s(&"é".repeat(11))).unwrap(), None);
    assert_eq!(check_name(&s(&"€".repeat(10))).unwrap(), None);
    assert_eq!(check_name(&PhpValue::Int(123)).unwrap(), None);
    assert_eq!(check_name(&PhpValue::Null).unwrap(), bad);
    match check_name(&list(vec![s("genre")])) {
        Err(TaxonomyError::Type(message)) => assert_eq!(
            message,
            "strlen(): Argument #1 ($string) must be of type string, array given"
        ),
        other => panic!("not a TypeError: {other:?}"),
    }
    assert_eq!(NAME_LENGTH_VERSION, "4.2.0");
}

#[test]
fn default_labels_translate_in_wordpress_order() {
    let t = Untranslated::default();
    let labels = default_labels(&t);
    assert_eq!(labels.len(), 28);
    assert_eq!(labels[0].0, "name");
    assert_eq!(labels[27].0, "item_link_description");
    let calls = t.calls.borrow();
    assert_eq!(calls[0].0, "The name is how it appears on your site.");
    assert!(calls[1].0.starts_with("The &#8220;slug&#8221;"));
    assert!(calls[2].0.starts_with("Assign a parent term"));
    assert!(calls[3].0.starts_with("The description is not prominent"));
    assert_eq!(
        calls[4],
        (
            "Tags".to_string(),
            Some("taxonomy general name".to_string())
        )
    );
    let popular = labels.iter().find(|(k, _)| *k == "popular_items").unwrap();
    assert_eq!(popular.1, [Some("Popular Tags".to_string()), None]);
}

#[test]
fn labels_legacy_helps_and_no_tagcloud() {
    let state = props(vec![
        ("helps", s("Use commas")),
        ("no_tagcloud", s("None here")),
    ]);
    assert_eq!(label(&state, "separate_items_with_commas"), s("Use commas"));
    assert_eq!(label(&state, "not_found"), s("None here"));
    let kept = props(vec![
        ("helps", s("x")),
        (
            "labels",
            arr(vec![("separate_items_with_commas", s("kept"))]),
        ),
    ]);
    assert_eq!(label(&kept, "separate_items_with_commas"), s("kept"));
}

#[test]
fn labels_fill_ins() {
    let state = props(vec![("label", s("Genres"))]);
    for name in [
        "name",
        "singular_name",
        "menu_name",
        "all_items",
        "archives",
        "name_admin_bar",
    ] {
        assert_eq!(label(&state, name), s("Genres"), "{name}");
    }
    assert_eq!(label(&state, "template_name"), s("Genres Archives"));
    let flat = props(vec![]);
    assert_eq!(label(&flat, "name"), s("Tags"));
    assert_eq!(label(&flat, "menu_name"), s("Tags"));
    assert_eq!(label(&flat, "template_name"), s("Tag Archives"));
    assert_eq!(label(&flat, "name_admin_bar"), s("genre"));
}

#[test]
fn link_category_keeps_null_popular_items() {
    let state = props(vec![(
        "labels",
        arr(vec![
            ("name", s("Link Categories")),
            ("popular_items", PhpValue::Null),
        ]),
    )]);
    assert_eq!(label(&state, "popular_items"), PhpValue::Null);
    let tree = props(vec![("hierarchical", yes())]);
    assert_eq!(label(&tree, "popular_items"), PhpValue::Null);
    assert_eq!(label(&tree, "name"), s("Categories"));
}

#[test]
fn filtered_labels_merge_over_defaults() {
    let t = Untranslated::default();
    let mut state = resolve(vec![], &OUTSIDE);
    let steps = taxonomy_labels(&mut state, &default_labels(&t), &t);
    let merged = merge_filtered_labels(
        &steps.defaults,
        &arr(vec![("name", s("Kinds")), ("extra", s("E"))]),
    );
    let PhpValue::Object { class, properties } = &merged else {
        panic!("not an object")
    };
    assert_eq!(class, "stdClass");
    let items = PhpValue::Array(properties.clone());
    assert_eq!(at(&items, "name"), &s("Kinds"));
    assert_eq!(at(&items, "singular_name"), &s("Tag"));
    assert_eq!(properties.last().unwrap().0, PhpKey::Str(b"extra".to_vec()));
    let scalar = merge_filtered_labels(&steps.defaults, &s("nope"));
    let PhpValue::Object { properties, .. } = &scalar else {
        panic!("not an object")
    };
    assert_eq!(properties.last().unwrap(), &(PhpKey::Int(0), s("nope")));
    // The argument's labels became an object, as WordPress leaves them.
    assert!(matches!(state.labels, PhpValue::Object { .. }));
}

#[test]
fn add_rewrite_steps_hierarchical_tag() {
    let tree = resolve(
        vec![
            ("hierarchical", yes()),
            ("rewrite", arr(vec![("hierarchical", yes())])),
        ],
        &PERMALINKS,
    );
    let steps = add_rewrite_steps(&tree, &PERMALINKS);
    assert_eq!(steps.query_var, Some(s("genre")));
    assert_eq!(
        steps.tag,
        Some((b"%genre%".to_vec(), b"(.+?)".to_vec(), b"genre=".to_vec()))
    );
    let (name, structure, _) = steps.permastruct.expect("a permastruct");
    assert_eq!(
        (name, structure),
        (b"genre".to_vec(), b"genre/%genre%".to_vec())
    );
    let flat = resolve(vec![("query_var", no()), ("rewrite", yes())], &PERMALINKS);
    let steps = add_rewrite_steps(&flat, &PERMALINKS);
    assert_eq!(steps.query_var, None);
    assert_eq!(
        steps.tag,
        Some((
            b"%genre%".to_vec(),
            b"([^/]+)".to_vec(),
            b"taxonomy=genre&term=".to_vec()
        ))
    );
    let none = add_rewrite_steps(&resolve(vec![], &OUTSIDE), &OUTSIDE);
    assert_eq!((none.tag, none.permastruct), (None, None));
    let removal = remove_rewrite_steps(&flat);
    assert_eq!(removal.query_var, None);
    assert_eq!(removal.tag.map(|t| t.0), Some(b"%genre%".to_vec()));
}

#[test]
fn rest_controller_class_choice() {
    assert_eq!(rest_controller_class(&resolve(vec![], &OUTSIDE)), None);
    assert_eq!(
        rest_controller_class(&resolve(vec![("show_in_rest", yes())], &OUTSIDE)),
        Some(b"WP_REST_Terms_Controller".to_vec())
    );
    assert_eq!(
        rest_controller_class(&resolve(
            vec![
                ("show_in_rest", yes()),
                ("rest_controller_class", s("My_Controller"))
            ],
            &OUTSIDE
        )),
        Some(b"My_Controller".to_vec())
    );
}
