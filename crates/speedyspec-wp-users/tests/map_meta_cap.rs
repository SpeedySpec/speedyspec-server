//! `map_meta_cap()`'s rules, `has_cap()`'s Specification and the grant filters, over the recorded fixture with the
//! real Hook API.

mod support;

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_php_serialize::{PhpKey, PhpValue, from_hook_value, to_hook_value};
use speedyspec_wp_hooks::{IgnoreDeprecations, WpHookApi};
use speedyspec_wp_hooks_contracts::{Callback, HookName, HookValue};
use speedyspec_wp_hooks_memory::MemoryHookStore;
use speedyspec_wp_users::{
    CapabilityPorts, HasCapStart, MapMetaCap, grant_install_languages, grant_resume_extensions,
    grant_site_health, has_cap_finish, has_cap_start,
};
use support::{World, arr, from_recorded, list, s, steps};

fn world() -> World {
    let step = steps()
        .into_iter()
        .find(|st| st.scenario == "map_posts" && st.call == "compat_caps_world")
        .expect("the recorded world");
    World::from_recorded(&from_recorded(&step.returned))
}

fn hooks() -> WpHookApi {
    WpHookApi::new(Rc::new(MemoryHookStore::new()), Rc::new(IgnoreDeprecations))
}

fn ports<'a>(world: &'a World, hooks: &'a WpHookApi) -> CapabilityPorts<'a> {
    CapabilityPorts {
        hooks,
        options: &world.options,
        network: &world.network,
        posts: world,
        terms: world,
        comments: world,
        meta: world,
        file_mods: world,
        constants: world,
        sites: &world.sites,
        users: world,
        translator: world,
        notices: world,
        super_admins: None,
    }
}

fn map(
    world: &World,
    hooks: &WpHookApi,
    cap: &str,
    user: PhpValue,
    args: Vec<PhpValue>,
) -> PhpValue {
    let args: Vec<HookValue> = args.iter().map(to_hook_value).collect();
    let answer = MapMetaCap::new(ports(world, hooks))
        .map(&s(cap), &user, &args)
        .expect("map_meta_cap");
    from_hook_value(&answer).expect("a plain answer")
}

fn id(world: &World, label: &str) -> PhpValue {
    PhpValue::Int(world.ids[label])
}

fn names(caps: &[&str]) -> PhpValue {
    list(caps.iter().map(|c| s(c)).collect())
}

/// Records every call of `hook` with its arguments, handing the value on.
fn record(hooks: &WpHookApi, hook: &str) -> Rc<RefCell<Vec<Vec<PhpValue>>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let log = seen.clone();
    hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust("record", move |args: &[HookValue]| {
                log.borrow_mut().push(
                    args.iter()
                        .map(|a| from_hook_value(a).unwrap_or(PhpValue::Null))
                        .collect(),
                );
                Ok(args[0].clone())
            }),
            &HookValue::Int(10),
            99,
        )
        .expect("add_filter");
    seen
}

fn answer(hooks: &WpHookApi, hook: &str, value: bool) {
    hooks
        .add_filter(
            &HookName::from(hook),
            Callback::rust(hook, move |_: &[HookValue]| Ok(HookValue::Bool(value))),
            &HookValue::Int(10),
            6,
        )
        .expect("add_filter");
}

#[test]
fn cap_rewritten_for_filter() {
    let mut world = world();
    let legacy = world
        .post_types
        .get_mut(b"legacy".as_slice())
        .expect("legacy");
    legacy
        .cap
        .retain(|(k, _)| !matches!(k, PhpKey::Str(n) if n == b"edit_post" || n == b"edit_page"));
    legacy
        .cap
        .push((PhpKey::Str(b"edit_post".to_vec()), s("edit_legacy")));
    let hooks = hooks();
    let seen = record(&hooks, "map_meta_cap");
    let au = id(&world, "user:au");
    let post = id(&world, "post:legacy");
    assert_eq!(
        map(&world, &hooks, "edit_post", au.clone(), vec![post.clone()]),
        names(&["edit_legacy"])
    );
    assert_eq!(
        seen.borrow()[0][1],
        s("edit_legacy"),
        "edit_post is rewritten for the filter"
    );
    // edit_page reads a capability the cap object lacks: null, and the filter gets edit_page unchanged.
    assert_eq!(
        map(&world, &hooks, "edit_page", au, vec![post]),
        list(vec![PhpValue::Null])
    );
    assert_eq!(seen.borrow()[1][1], s("edit_page"));
}

#[test]
fn user_id_types() {
    let world = world();
    let hooks = hooks();
    let ed = world.ids["user:ed"];
    let ed_string = PhpValue::Str(ed.to_string().into_bytes());
    // edit_user of themselves needs the strict int: a string id isn't themselves.
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_user",
            PhpValue::Int(ed),
            vec![PhpValue::Int(ed)]
        ),
        names(&[])
    );
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_user",
            ed_string.clone(),
            vec![PhpValue::Int(ed)]
        ),
        names(&["edit_users"])
    );
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_user",
            PhpValue::Int(ed),
            vec![ed_string]
        ),
        names(&[])
    );
    // $user_id < 1, loosely.
    for nobody in [
        s("0"),
        PhpValue::Null,
        PhpValue::Int(-1),
        PhpValue::Bool(false),
    ] {
        assert_eq!(
            map(&world, &hooks, "edit_users", nobody, vec![]),
            names(&["do_not_allow"])
        );
    }
    assert_eq!(
        map(&world, &hooks, "edit_users", PhpValue::Bool(true), vec![]),
        names(&["edit_users"])
    );
    // isset( $args[0] ) is false for null.
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_user",
            PhpValue::Int(ed),
            vec![PhpValue::Null]
        ),
        names(&["edit_users"])
    );
}

#[test]
fn meta_caps_fire_the_right_auth_filter() {
    let world = world();
    let au = id(&world, "user:au");
    let post = id(&world, "post:publish");
    // No callback: a public key is allowed, a protected one adds the capability itself.
    let hooks = hooks();
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post_meta",
            au.clone(),
            vec![post.clone(), s("public_key")]
        ),
        names(&["edit_published_posts"])
    );
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post_meta",
            au.clone(),
            vec![post.clone(), s("_secret")]
        ),
        names(&["edit_published_posts", "edit_post_meta"])
    );
    // The _for_{subtype} filter wins over the plain one when it has callbacks.
    let hooks = self::hooks();
    answer(&hooks, "auth_post_meta_public_key", true);
    answer(&hooks, "auth_post_meta_public_key_for_post", false);
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post_meta",
            au.clone(),
            vec![post.clone(), s("public_key")]
        ),
        names(&["edit_published_posts", "edit_post_meta"])
    );
    // The plain one alone.
    let hooks = self::hooks();
    answer(&hooks, "auth_post_meta__secret", true);
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post_meta",
            au.clone(),
            vec![post.clone(), s("_secret")]
        ),
        names(&["edit_published_posts"])
    );
    // The deprecated filter runs only with callbacks, after a deprecation notice.
    let hooks = self::hooks();
    answer(&hooks, "auth_post_post_meta__secret", true);
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post_meta",
            au,
            vec![post, s("_secret")]
        ),
        names(&["edit_published_posts"])
    );
    let notices = world.notices.borrow();
    assert_eq!(notices.len(), 1);
    assert_eq!(
        notices[0],
        arr(vec![(
            "deprecated_hook",
            list(vec![
                s("auth_post_post_meta__secret"),
                s("auth_post_meta__secret_for_post"),
                s("4.9.8"),
                s("")
            ])
        )])
    );
}

#[test]
fn default_maps_block_caps_and_aliases() {
    let mut world = world();
    let hooks = hooks();
    let au = id(&world, "user:au");
    assert_eq!(
        map(&world, &hooks, "edit_others_blocks", au.clone(), vec![]),
        names(&["edit_others_posts"])
    );
    assert_eq!(
        map(&world, &hooks, "not_a_capability", au.clone(), vec![]),
        names(&["not_a_capability"])
    );
    world
        .meta_caps
        .push((PhpKey::Str(b"read_book".to_vec()), s("read_post")));
    let seen = record(&hooks, "map_meta_cap");
    let post = id(&world, "post:publish");
    assert_eq!(
        map(&world, &hooks, "read_book", au, vec![post]),
        names(&["read"])
    );
    assert_eq!(
        seen.borrow().len(),
        1,
        "the alias returns the inner call's filtered answer unfiltered"
    );
    assert_eq!(seen.borrow()[0][1], s("read_post"));
}

#[test]
fn missing_argument_notices() {
    let world = world();
    let hooks = hooks();
    let au = id(&world, "user:au");
    for (cap, noun) in [
        ("edit_post", "post"),
        ("edit_page", "page"),
        ("edit_comment", "comment"),
        ("edit_term", "term"),
        ("edit_user_meta", "user"),
        ("add_comment_meta", "comment"),
    ] {
        assert_eq!(
            map(&world, &hooks, cap, au.clone(), vec![]),
            names(&["do_not_allow"]),
            "{cap}"
        );
        let last = world.notices.borrow().last().cloned().expect("a notice");
        let message = format!(
            "When checking for the <code>{cap}</code> capability, you must always check it against a specific {noun}."
        );
        assert_eq!(
            last,
            arr(vec![(
                "notice",
                list(vec![s("map_meta_cap"), s(&message), s("6.1.0")])
            )]),
            "{cap}"
        );
    }
}

#[test]
fn trash_uses_meta_status() {
    let world = world();
    let hooks = hooks();
    let au = id(&world, "user:au");
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post",
            au.clone(),
            vec![id(&world, "post:trash_was_published")]
        ),
        names(&["edit_published_posts"])
    );
    assert_eq!(
        map(
            &world,
            &hooks,
            "delete_post",
            au,
            vec![id(&world, "post:trash_was_draft")]
        ),
        names(&["delete_posts"])
    );
}

#[test]
fn privacy_page_adds_manage_privacy_options() {
    let world = world();
    let hooks = hooks();
    let seen = record(&hooks, "map_meta_cap");
    let au = id(&world, "user:au");
    assert_eq!(
        map(
            &world,
            &hooks,
            "edit_post",
            au,
            vec![id(&world, "post:privacy_page")]
        ),
        names(&["edit_pages", "manage_options"])
    );
    assert_eq!(
        seen.borrow().len(),
        2,
        "the inner manage_privacy_options call is filtered too"
    );
}

#[test]
fn has_cap_spec() {
    let caps = names(&["edit_posts", "do_not_allow"]);
    assert_eq!(
        has_cap_start(caps.clone(), &s("edit_posts"), 3, &[], true).unwrap(),
        HasCapStart::Answer(false)
    );
    assert_eq!(
        has_cap_start(names(&["edit_posts"]), &s("edit_posts"), 3, &[], true).unwrap(),
        HasCapStart::Answer(true)
    );
    let HasCapStart::Filter { caps: mapped, args } = has_cap_start(
        names(&["edit_posts"]),
        &s("edit_post"),
        3,
        &[to_hook_value(&PhpValue::Int(9))],
        false,
    )
    .unwrap() else {
        panic!("a filter step");
    };
    assert_eq!(
        from_hook_value(&args).expect("plain"),
        list(vec![s("edit_post"), PhpValue::Int(3), PhpValue::Int(9)])
    );
    // exist is granted after the filter, and do_not_allow never counts.
    assert!(has_cap_finish(arr(vec![]), &names(&["exist"])));
    assert!(!has_cap_finish(
        arr(vec![("do_not_allow", PhpValue::Bool(true))]),
        &names(&["do_not_allow"])
    ));
    assert!(has_cap_finish(arr(vec![("edit_posts", s("1"))]), &mapped));
    assert!(!has_cap_finish(arr(vec![("edit_posts", s("0"))]), &mapped));
    assert!(!has_cap_finish(
        arr(vec![("edit_posts", PhpValue::Bool(true))]),
        &names(&["edit_posts", "x"])
    ));
}

#[test]
fn has_cap_refuses_a_non_array_for_a_super_admin() {
    // A map_meta_cap callback answering a string: WordPress's in_array( 'do_not_allow', $caps, true ) throws a
    // TypeError, so nothing is granted.
    let answer = has_cap_start(s("do_not_allow"), &s("edit_posts"), 3, &[], true);
    assert!(
        matches!(answer, Err(speedyspec_wp_users_contracts::UserError::Type(ref m)) if m.starts_with("in_array(): Argument #2 ($haystack) must be of type array")),
        "{answer:?}"
    );
}

#[test]
fn grants() {
    let t = PhpValue::Bool(true);
    assert_eq!(
        grant_install_languages(arr(vec![("update_core", t.clone())])),
        arr(vec![
            ("update_core", t.clone()),
            ("install_languages", t.clone())
        ])
    );
    assert_eq!(
        grant_install_languages(arr(vec![("install_plugins", s("0"))])),
        arr(vec![("install_plugins", s("0"))])
    );
    assert_eq!(
        grant_resume_extensions(arr(vec![
            ("switch_themes", PhpValue::Int(1)),
            ("activate_plugins", t.clone())
        ])),
        arr(vec![
            ("switch_themes", PhpValue::Int(1)),
            ("activate_plugins", t.clone()),
            ("resume_plugins", t.clone()),
            ("resume_themes", t.clone())
        ])
    );
    assert_eq!(
        grant_site_health(arr(vec![("install_plugins", t.clone())]), false),
        arr(vec![("install_plugins", t.clone())])
    );
    assert_eq!(
        grant_site_health(arr(vec![("install_plugins", t.clone())]), true),
        arr(vec![
            ("install_plugins", t.clone()),
            ("view_site_health_checks", t)
        ])
    );
}
