//! The Rust taxonomy registry and the reads over any registry source (taxonomy.php, WordPress 7.2-RC2).

mod support;

use std::cell::RefCell;

use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{PostType, PostTypeName, PostTypes};
use speedyspec_wp_taxonomy::{
    FilterOperator, InitialContext, RegistryPorts, ResolveContext, TaxonomyReader,
    TaxonomyRegistry, add_object_type, filter_operator, initial_calls, remove_object_type,
};
use speedyspec_wp_taxonomy_contracts::conformance::taxonomies_suite;
use speedyspec_wp_taxonomy_contracts::{Notices, Taxonomies, TaxonomyName, TermError};
use support::{TableFormatting, Untranslated, arr, at, list, pairs, s};

const OUTSIDE: ResolveContext = ResolveContext {
    is_admin: false,
    permalink_structure: false,
};

#[derive(Default)]
struct Notes(RefCell<Vec<(String, String, String)>>);

impl Notices for Notes {
    fn doing_it_wrong(&self, function: &str, message: &str, version: &str) {
        self.0
            .borrow_mut()
            .push((function.into(), message.into(), version.into()));
    }
}

struct Types(Vec<&'static str>);

impl PostTypes for Types {
    fn post_type(&self, name: &str) -> Option<PostType> {
        self.0
            .contains(&name)
            .then(|| PostType::new(PostTypeName::new(name), Vec::new()))
    }

    fn post_types(&self) -> Vec<PostType> {
        Vec::new()
    }
}

struct Ports {
    t: Untranslated,
    f: TableFormatting,
    n: Notes,
}

impl Ports {
    fn new() -> Self {
        Self {
            t: Untranslated::default(),
            f: TableFormatting::default(),
            n: Notes::default(),
        }
    }

    fn ports(&self) -> RegistryPorts<'_> {
        RegistryPorts {
            translator: &self.t,
            formatting: &self.f,
            notices: &self.n,
        }
    }
}

fn register(
    reg: &mut TaxonomyRegistry,
    ports: &Ports,
    name: PhpValue,
    args: Vec<(&str, PhpValue)>,
) {
    reg.register(&name, &s("post"), pairs(args), &OUTSIDE, &ports.ports())
        .expect("no failure")
        .expect("registers");
}

fn names(reg: &dyn Taxonomies) -> Vec<Vec<u8>> {
    reg.taxonomies()
        .unwrap()
        .into_iter()
        .map(|t| t.name.as_bytes().to_vec())
        .collect()
}

#[test]
fn conformance() {
    taxonomies_suite(&|seed| {
        let mut reg = TaxonomyRegistry::default();
        for object in seed {
            reg.insert(object.name, object.state);
        }
        Box::new(reg)
    });
}

#[test]
fn reregistration_keeps_position() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    for name in ["alpha", "beta", "gamma"] {
        register(&mut reg, &ports, s(name), vec![]);
    }
    register(
        &mut reg,
        &ports,
        s("beta"),
        vec![("hierarchical", PhpValue::Bool(true))],
    );
    assert_eq!(
        names(&reg),
        vec![b"alpha".to_vec(), b"beta".to_vec(), b"gamma".to_vec()]
    );
    let beta = reg.taxonomy(b"beta").unwrap().unwrap();
    assert_eq!(beta.state.hierarchical, PhpValue::Bool(true));
}

#[test]
fn bad_name_notices_and_errors() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    let answer = reg
        .register(&s("0"), &s("post"), Vec::new(), &OUTSIDE, &ports.ports())
        .unwrap();
    assert_eq!(answer, Err(TermError::TaxonomyLengthInvalid));
    assert_eq!(
        *ports.n.0.borrow(),
        vec![(
            "register_taxonomy".to_string(),
            "Taxonomy names must be between 1 and 32 characters in length.".to_string(),
            "4.2.0".to_string()
        )]
    );
    assert!(names(&reg).is_empty());
}

#[test]
fn int_names_key_as_php_does() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    let key = reg
        .register(
            &PhpValue::Int(123),
            &s("post"),
            Vec::new(),
            &OUTSIDE,
            &ports.ports(),
        )
        .unwrap()
        .unwrap();
    assert_eq!(key, TaxonomyName::new("123"));
    assert_eq!(key.key(), PhpKey::Int(123));
    let reader = TaxonomyReader::new(&reg);
    assert!(!reader.exists(&PhpValue::Int(123)).unwrap());
    assert!(reader.exists(&s("123")).unwrap());
}

#[test]
fn builtin_cannot_be_unregistered() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    register(
        &mut reg,
        &ports,
        s("core"),
        vec![("_builtin", PhpValue::Bool(true))],
    );
    register(&mut reg, &ports, s("genre"), vec![]);
    assert_eq!(reg.unregister(b"core"), Err(TermError::BuiltinTaxonomy));
    assert_eq!(reg.unregister(b"nope"), Err(TermError::InvalidTaxonomy));
    assert_eq!(reg.unregister(b"genre"), Ok(()));
    assert_eq!(names(&reg), vec![b"core".to_vec()]);
}

#[test]
fn for_object_type_needs_a_post_type() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    register(&mut reg, &ports, s("genre"), vec![]);
    let types = Types(vec!["post", "page"]);
    assert!(reg.register_for_object_type(b"genre", &s("page"), &types));
    assert!(reg.register_for_object_type(b"genre", &s("page"), &types));
    assert!(!reg.register_for_object_type(b"genre", &s("book"), &types));
    assert!(!reg.register_for_object_type(b"nope", &s("post"), &types));
    let genre = reg.taxonomy(b"genre").unwrap().unwrap();
    assert_eq!(genre.state.object_type, list(vec![s("post"), s("page")]));
    assert!(reg.unregister_for_object_type(b"genre", &s("page"), &types));
    assert!(!reg.unregister_for_object_type(b"genre", &s("page"), &types));
    let genre = reg.taxonomy(b"genre").unwrap().unwrap();
    assert_eq!(genre.state.object_type, list(vec![s("post")]));
}

#[test]
fn array_filter_drops_falsy_types() {
    let current = list(vec![s("post"), s("0"), s("")]);
    assert_eq!(
        add_object_type(&current, &s("page")),
        PhpValue::Array(vec![
            (PhpKey::Int(0), s("post")),
            (PhpKey::Int(3), s("page"))
        ])
    );
    let gapped = PhpValue::Array(vec![
        (PhpKey::Int(0), s("post")),
        (PhpKey::Int(3), s("page")),
    ]);
    assert_eq!(
        add_object_type(&gapped, &s("book")),
        PhpValue::Array(vec![
            (PhpKey::Int(0), s("post")),
            (PhpKey::Int(3), s("page")),
            (PhpKey::Int(4), s("book"))
        ])
    );
}

#[test]
fn remove_missing_type_is_false() {
    let current = list(vec![s("post"), s("page")]);
    assert_eq!(remove_object_type(&current, &s("book")), None);
    assert_eq!(remove_object_type(&current, &PhpValue::Int(0)), None);
    assert_eq!(
        remove_object_type(&current, &s("post")),
        Some(PhpValue::Array(vec![(PhpKey::Int(1), s("page"))]))
    );
}

#[test]
fn exists_requires_a_string() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    register(
        &mut reg,
        &ports,
        s("genre"),
        vec![("hierarchical", s("yes"))],
    );
    let reader = TaxonomyReader::new(&reg);
    assert!(reader.exists(&s("genre")).unwrap());
    assert!(!reader.exists(&s("Genre")).unwrap());
    assert!(!reader.exists(&PhpValue::Null).unwrap());
    assert!(!reader.exists(&list(vec![s("genre")])).unwrap());
    assert_eq!(reader.is_hierarchical(&s("genre")).unwrap(), s("yes"));
    assert_eq!(
        reader.is_hierarchical(&s("nope")).unwrap(),
        PhpValue::Bool(false)
    );
}

#[test]
fn unknown_operator_matches_nothing() {
    assert_eq!(filter_operator(&s("and")), Some(FilterOperator::And));
    assert_eq!(filter_operator(&s("Or")), Some(FilterOperator::Or));
    assert_eq!(filter_operator(&s("NOT")), Some(FilterOperator::Not));
    assert_eq!(filter_operator(&s("xor")), None);
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    register(&mut reg, &ports, s("genre"), vec![]);
    let reader = TaxonomyReader::new(&reg);
    let args = pairs(vec![("public", PhpValue::Bool(true))]);
    assert!(reader.list(&args, &s("xor")).unwrap().is_empty());
    assert_eq!(
        reader.list(&args, &s("and")).unwrap(),
        vec![TaxonomyName::new("genre")]
    );
    assert!(reader.list(&args, &s("not")).unwrap().is_empty());
}

#[test]
fn empty_args_match_all() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    register(&mut reg, &ports, s("genre"), vec![]);
    register(
        &mut reg,
        &ports,
        s("topic"),
        vec![("public", PhpValue::Bool(false))],
    );
    let reader = TaxonomyReader::new(&reg);
    for op in ["and", "or", "not", "xor"] {
        assert_eq!(reader.list(&[], &s(op)).unwrap().len(), 2, "{op}");
    }
    let loose = |v: PhpValue| {
        reader
            .list(&pairs(vec![("public", v)]), &s("and"))
            .unwrap()
            .len()
    };
    assert_eq!(loose(PhpValue::Int(1)), 1);
    assert_eq!(loose(s("1")), 1);
    assert_eq!(loose(s("yes")), 1);
    assert_eq!(loose(PhpValue::Int(0)), 1);
    // A null property is never isset(), whatever it is compared with.
    assert_eq!(
        reader
            .list(&pairs(vec![("sort", PhpValue::Null)]), &s("and"))
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn object_taxonomies_compare_as_strings() {
    let ports = Ports::new();
    let mut reg = TaxonomyRegistry::default();
    reg.register(
        &s("genre"),
        &list(vec![s("post"), s("5")]),
        Vec::new(),
        &OUTSIDE,
        &ports.ports(),
    )
    .unwrap()
    .unwrap();
    reg.register(
        &s("topic"),
        &s("page"),
        Vec::new(),
        &OUTSIDE,
        &ports.ports(),
    )
    .unwrap()
    .unwrap();
    let reader = TaxonomyReader::new(&reg);
    assert_eq!(
        reader.object_taxonomies(&[s("post")]).unwrap(),
        vec![TaxonomyName::new("genre")]
    );
    assert_eq!(
        reader.object_taxonomies(&[PhpValue::Int(5)]).unwrap(),
        vec![TaxonomyName::new("genre")]
    );
    assert_eq!(
        reader
            .object_taxonomies(&[s("post"), s("page")])
            .unwrap()
            .len(),
        2
    );
    assert!(
        reader
            .object_taxonomies(&[s("nothing")])
            .unwrap()
            .is_empty()
    );
}

fn initial(ctx: InitialContext) -> TaxonomyRegistry {
    let ports = Ports::new();
    TaxonomyRegistry::with_initial(&ctx, &OUTSIDE, &ports.ports())
}

fn context() -> InitialContext {
    InitialContext {
        did_init: false,
        post_format_base: s("type"),
        category_base: s(""),
        tag_base: s(""),
        using_index_permalinks: false,
        theme_supports_post_formats: false,
    }
}

#[test]
fn initial_without_init_has_no_rewrite() {
    let t = Untranslated::default();
    let calls = initial_calls(&context(), &t);
    let order: Vec<&str> = calls.iter().map(|c| c.name).collect();
    assert_eq!(
        order,
        [
            "category",
            "post_tag",
            "nav_menu",
            "link_category",
            "post_format",
            "wp_theme",
            "wp_template_part_area",
            "wp_pattern_category"
        ]
    );
    for call in &calls[..2] {
        assert_eq!(
            at(&PhpValue::Array(call.args.clone()), "rewrite"),
            &PhpValue::Bool(false)
        );
    }
    let reg = initial(context());
    assert_eq!(names(&reg).len(), 8);
    let category = reg.taxonomy(b"category").unwrap().unwrap();
    assert_eq!(category.state.query_var, s("category_name"));
    assert_eq!(category.state.builtin, PhpValue::Bool(true));
    let format = reg.taxonomy(b"post_format").unwrap().unwrap();
    assert_eq!(format.state.show_in_nav_menus, PhpValue::Bool(false));
}

#[test]
fn initial_after_init_reads_bases() {
    let t = Untranslated::default();
    let rewrite = |ctx: InitialContext, name: &str| {
        initial_calls(&ctx, &t)
            .into_iter()
            .find(|c| c.name == name)
            .map(|c| at(&PhpValue::Array(c.args), "rewrite").clone())
            .unwrap()
    };
    let based = InitialContext {
        did_init: true,
        category_base: s("topics"),
        ..context()
    };
    assert_eq!(
        rewrite(based, "category"),
        arr(vec![
            ("hierarchical", PhpValue::Bool(true)),
            ("slug", s("topics")),
            ("with_front", PhpValue::Bool(false)),
            ("ep_mask", PhpValue::Int(512)),
        ])
    );
    let indexed = InitialContext {
        did_init: true,
        category_base: s("topics"),
        using_index_permalinks: true,
        ..context()
    };
    assert_eq!(
        at(&rewrite(indexed, "category"), "with_front"),
        &PhpValue::Bool(true)
    );
    let plain = InitialContext {
        did_init: true,
        ..context()
    };
    assert_eq!(at(&rewrite(plain, "post_tag"), "slug"), &s("tag"));
    assert_eq!(
        at(
            &rewrite(context_with(true, s("type")), "post_format"),
            "slug"
        ),
        &s("type")
    );
    assert_eq!(
        rewrite(context_with(true, s("")), "post_format"),
        PhpValue::Bool(false)
    );
}

fn context_with(did_init: bool, base: PhpValue) -> InitialContext {
    InitialContext {
        did_init,
        post_format_base: base,
        ..context()
    }
}
