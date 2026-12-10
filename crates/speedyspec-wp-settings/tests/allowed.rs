//! `wp_get_allowed_options()` and `_wp_admin_classic_allowed_options()`, named after the reference's
//! `wpGetAllowedOptions` cases, plus the conditions and filters of the reference's list.

mod support;

use std::rc::Rc;

use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, HasFilterResult, HookName, HookValue, Key,
};
use speedyspec_wp_settings::{
    OPTION_UPDATE_FILTER, REST_ALLOWED_OPTIONS_END, REST_ALLOWED_OPTIONS_START,
};
use speedyspec_wp_settings_contracts::AllowedOptions;
use support::*;

const GENERAL: &[&str] = &[
    "blogname",
    "blogdescription",
    "site_icon",
    "gmt_offset",
    "date_format",
    "time_format",
    "start_of_week",
    "timezone_string",
    "WPLANG",
    "new_admin_email",
];

#[test]
fn allowed_options_core_groups_single_site() {
    let a = allowed(Rc::new(FakeState::default()), FakeSite::default());
    let value = a.api.allowed_options_value().unwrap();
    assert_eq!(
        keys(&value),
        [
            "general",
            "discussion",
            "media",
            "reading",
            "writing",
            "misc",
            "options",
            "privacy"
        ]
    );
    let mut general: Vec<&str> = GENERAL.to_vec();
    general.extend(["siteurl", "home", "users_can_register", "default_role"]);
    assert_eq!(names(&value, "general"), general);
    assert_eq!(names(&value, "discussion").len(), 25);
    assert_eq!(names(&value, "discussion")[24], "wp_notes_notify");
    assert_eq!(
        names(&value, "media"),
        [
            "thumbnail_size_w",
            "thumbnail_size_h",
            "thumbnail_crop",
            "medium_size_w",
            "medium_size_h",
            "large_size_w",
            "large_size_h",
            "image_default_size",
            "image_default_align",
            "image_default_link_type",
            "uploads_use_yearmonth_folders",
        ]
    );
    assert_eq!(
        names(&value, "reading"),
        [
            "posts_per_page",
            "posts_per_rss",
            "rss_use_excerpt",
            "show_on_front",
            "page_on_front",
            "page_for_posts",
            "blog_public",
        ]
    );
    assert_eq!(
        names(&value, "writing"),
        [
            "default_category",
            "default_email_category",
            "default_link_category",
            "default_post_format",
            "mailserver_url",
            "mailserver_port",
            "mailserver_login",
            "mailserver_pass",
        ]
    );
    for empty in ["misc", "options", "privacy"] {
        assert!(names(&value, empty).is_empty(), "{empty}");
    }
    // The contract's view keeps the order.
    let groups = a.api.allowed_options().unwrap();
    assert_eq!(groups[0].0, "general");
    assert_eq!(groups[0].1[0], "blogname");
}

#[test]
fn allowed_options_network_site() {
    let site = FakeSite {
        multisite: true,
        options: [("blog_public".to_owned(), s("1"))].into_iter().collect(),
        ..FakeSite::default()
    };
    let a = allowed(Rc::new(FakeState::default()), site);
    let value = a.api.allowed_options_value().unwrap();
    assert_eq!(names(&value, "general"), GENERAL);
    assert!(!names(&value, "writing").contains(&"ping_sites".to_owned()));
    assert!(!names(&value, "media").contains(&"uploads_use_yearmonth_folders".to_owned()));
}

#[test]
fn allowed_options_conditions() {
    // Post by email off, a charset that is not UTF-8, an old database, both URL constants, a public blog and a custom
    // upload path.
    let site = FakeSite {
        constants: vec!["WP_SITEURL".into(), "WP_HOME".into()],
        options: [
            ("blog_public".to_owned(), s("1")),
            ("upload_path".to_owned(), s("files")),
        ]
        .into_iter()
        .collect(),
        site_options: [("initial_db_version".to_owned(), s("30000"))]
            .into_iter()
            .collect(),
        utf8: false,
        ..FakeSite::default()
    };
    let a = allowed(Rc::new(FakeState::default()), site);
    a.hooks
        .add_filter(
            &HookName::from("enable_post_by_email_configuration"),
            Callback::rust("off", |_: &[HookValue]| Ok(HookValue::Bool(false))),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let value = a.api.allowed_options_value().unwrap();
    let general = names(&value, "general");
    assert!(!general.contains(&"siteurl".to_owned()));
    assert!(!general.contains(&"home".to_owned()));
    assert_eq!(
        &general[general.len() - 2..],
        ["users_can_register", "default_role"]
    );
    assert_eq!(
        names(&value, "writing"),
        [
            "default_category",
            "default_email_category",
            "default_link_category",
            "default_post_format",
            "use_smilies",
            "use_balanceTags",
            "ping_sites",
        ]
    );
    assert_eq!(names(&value, "reading").last().unwrap(), "blog_charset");
    assert_eq!(
        &names(&value, "media")[10..],
        [
            "uploads_use_yearmonth_folders",
            "upload_path",
            "upload_url_path"
        ]
    );

    // `'1' === get_option( 'blog_public' )` is strict; the default upload path locks the paths; a missing database
    // version (false) is older than any.
    let site = FakeSite {
        options: [
            ("blog_public".to_owned(), HookValue::Int(1)),
            ("upload_path".to_owned(), s("wp-content/uploads")),
        ]
        .into_iter()
        .collect(),
        site_options: Default::default(),
        ..FakeSite::default()
    };
    let a = allowed(Rc::new(FakeState::default()), site);
    let value = a.api.allowed_options_value().unwrap();
    assert!(!names(&value, "writing").contains(&"ping_sites".to_owned()));
    assert!(names(&value, "writing").contains(&"use_smilies".to_owned()));
    assert!(!names(&value, "media").contains(&"upload_path".to_owned()));

    // An upload URL path alone unlocks both.
    let site = FakeSite {
        options: [("upload_url_path".to_owned(), s("https://cdn.test"))]
            .into_iter()
            .collect(),
        ..FakeSite::default()
    };
    let reads = {
        let a = allowed(Rc::new(FakeState::default()), site);
        let value = a.api.allowed_options_value().unwrap();
        assert!(names(&value, "media").contains(&"upload_path".to_owned()));
        assert!(!names(&value, "reading").contains(&"blog_charset".to_owned()));
        assert!(!names(&value, "writing").contains(&"use_smilies".to_owned()));
        a
    };
    drop(reads);
}

#[test]
fn allowed_options_reads_options_in_the_reference_order() {
    let site = Rc::new(FakeSite {
        options: [("upload_path".to_owned(), s("files"))]
            .into_iter()
            .collect(),
        ..FakeSite::default()
    });
    let hooks = hooks();
    let api = speedyspec_wp_settings::WpAllowedOptions {
        state: Rc::new(FakeState::default()),
        hooks: hooks.clone(),
        site: site.clone(),
        deprecated_hook: Rc::new(HookDeprecated {
            hooks,
            notices: Default::default(),
        }),
        rest: Default::default(),
    };
    api.allowed_options_value().unwrap();
    assert_eq!(
        *site.reads.borrow(),
        [
            "site:initial_db_version",
            "blog_public",
            "upload_url_path",
            "upload_path",
            "upload_path",
        ]
    );
}

#[test]
fn allowed_options_filter_and_deprecated_filter() {
    let a = allowed(Rc::new(FakeState::default()), FakeSite::default());
    // Without a callback, the deprecated filter gives no notice.
    a.api.allowed_options_value().unwrap();
    assert!(a.deprecated.notices.borrow().is_empty());
    let append = |name: &'static str| {
        move |args: &[HookValue]| {
            let HookValue::Array(mut items) = args[0].clone() else {
                panic!("not an array")
            };
            items.push((Key::Str(name.into()), list(&[name])));
            Ok(HookValue::Array(items))
        }
    };
    a.hooks
        .add_filter(
            &HookName::from("whitelist_options"),
            Callback::rust("old", append("old_group")),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    a.hooks
        .add_filter(
            &HookName::from("allowed_options"),
            Callback::rust("new", append("new_group")),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    let value = a.api.allowed_options_value().unwrap();
    let k = keys(&value);
    assert_eq!(&k[k.len() - 2..], ["old_group", "new_group"]);
    assert_eq!(
        *a.deprecated.notices.borrow(),
        ["whitelist_options|5.5.0|allowed_options|Please consider writing more inclusive code."]
    );
}

/// Registered groups reach the list through `option_update_filter` on `allowed_options`, as WordPress hooks it.
#[test]
fn registered_groups_merged() {
    let state = FakeState::with_registered(groups(&[
        ("general", &["acme_general", "blogname"]),
        ("acme", &["acme_one", "acme_two"]),
    ]));
    let a = allowed(state, FakeSite::default());
    // Not merged inline.
    let value = a.api.allowed_options_value().unwrap();
    assert!(!keys(&value).contains(&"acme".to_owned()));
    a.api.register_hooks().unwrap();
    let value = a.api.allowed_options_value().unwrap();
    let general = names(&value, "general");
    assert_eq!(general.last().unwrap(), "acme_general");
    assert_eq!(general.iter().filter(|n| *n == "blogname").count(), 1);
    assert_eq!(names(&value, "acme"), ["acme_one", "acme_two"]);
    let groups = a.api.allowed_options().unwrap();
    assert_eq!(
        groups.last().unwrap(),
        &(
            "acme".to_owned(),
            vec!["acme_one".to_owned(), "acme_two".to_owned()]
        )
    );
}

/// `add_allowed_options()`: a group that is not an array is replaced, names already there are not added twice.
#[test]
fn add_allowed_options_follows_wordpress() {
    let new = groups(&[("a", &["x", "y"]), ("b", &["z"])]);
    let base = HookValue::Array(vec![
        (Key::Str("a".into()), list(&["y"])),
        (Key::Str("b".into()), s("not a list")),
    ]);
    let merged = speedyspec_wp_settings::add_allowed_options(&new, base);
    assert_eq!(names(&merged, "a"), ["y", "x"]);
    assert_eq!(names(&merged, "b"), ["z"]);
    // A null base starts empty.
    let merged = speedyspec_wp_settings::add_allowed_options(&new, HookValue::Null);
    assert_eq!(keys(&merged), ["a", "b"]);
}

#[test]
fn option_update_filter_registered_at_priority_10() {
    let a = allowed(Rc::new(FakeState::default()), FakeSite::default());
    a.api.register_hooks().unwrap();
    let at = |hook: &str, id: &str| {
        a.hooks
            .has_filter(
                &HookName::from(hook),
                Some(&CallbackId(Some(id.into()))),
                None,
            )
            .unwrap()
    };
    assert_eq!(
        at("allowed_options", OPTION_UPDATE_FILTER),
        HasFilterResult::At(speedyspec_wp_hooks_contracts::ArrayKey::Int(10))
    );
    assert_eq!(
        at("rest_api_init", REST_ALLOWED_OPTIONS_START),
        HasFilterResult::At(speedyspec_wp_hooks_contracts::ArrayKey::Int(i64::MIN))
    );
    assert_eq!(
        at("rest_api_init", REST_ALLOWED_OPTIONS_END),
        HasFilterResult::At(speedyspec_wp_hooks_contracts::ArrayKey::Int(i64::MAX))
    );
}

#[test]
fn removing_option_update_filter_leaves_registered_groups_out() {
    let state = FakeState::with_registered(groups(&[("acme", &["acme_one"])]));
    let a = allowed(state, FakeSite::default());
    a.api.register_hooks().unwrap();
    a.hooks
        .remove_filter(
            &HookName::from("allowed_options"),
            CallbackId(Some(OPTION_UPDATE_FILTER.into())),
            &HookValue::Int(10),
        )
        .unwrap();
    let value = a.api.allowed_options_value().unwrap();
    assert!(!keys(&value).contains(&"acme".to_owned()));
}

/// What `rest_api_init` registers (between the recorders) is left out of the classic list, once per copy.
#[test]
fn classic_list_leaves_out_rest_registrations() {
    let state = FakeState::with_registered(groups(&[("general", &["acme_both"])]));
    let a = allowed(state.clone(), FakeSite::default());
    a.api.register_hooks().unwrap();
    let registering = state.clone();
    a.hooks
        .add_filter(
            &HookName::from("rest_api_init"),
            Callback::rust("register_initial_settings", move |_: &[HookValue]| {
                // register_setting( 'general', 'admin_email' ), 'site_logo', and a second copy of 'acme_both'.
                *registering.registered.borrow_mut() = groups(&[(
                    "general",
                    &["acme_both", "admin_email", "site_logo", "acme_both"],
                )]);
                Ok(HookValue::Null)
            }),
            &HookValue::Int(10),
            1,
        )
        .unwrap();
    a.hooks
        .do_action(&HookName::from("rest_api_init"), vec![])
        .unwrap();
    let full = a.api.allowed_options_value().unwrap();
    assert!(names(&full, "general").contains(&"admin_email".to_owned()));
    let classic = a.api.classic_allowed_options_value().unwrap();
    let general = names(&classic, "general");
    assert!(!general.contains(&"admin_email".to_owned()), "{general:?}");
    assert!(!general.contains(&"site_logo".to_owned()));
    assert!(general.contains(&"blogname".to_owned()));
    assert!(general.contains(&"timezone_string".to_owned()));
    assert_eq!(general.iter().filter(|n| *n == "acme_both").count(), 1);
    // The registry is put back.
    assert_eq!(
        *state.registered.borrow(),
        groups(&[(
            "general",
            &["acme_both", "admin_email", "site_logo", "acme_both"]
        )])
    );
    let groups = a.api.classic_allowed_options().unwrap();
    assert!(!groups[0].1.contains(&"admin_email".to_owned()));
}

#[test]
fn classic_list_keeps_plugin_registrations() {
    let state = FakeState::with_registered(groups(&[("general", &["acme_registered"])]));
    let a = allowed(state, FakeSite::default());
    a.api.register_hooks().unwrap();
    let classic = a.api.classic_allowed_options_value().unwrap();
    assert!(names(&classic, "general").contains(&"acme_registered".to_owned()));
}

/// The recorders count string names only, and an `end` without a `start` records nothing.
#[test]
fn rest_recorders_bracket_registrations() {
    let state = FakeState::with_registered(HookValue::Null);
    let a = allowed(state.clone(), FakeSite::default());
    a.api.record_rest_end();
    assert!(a.api.rest.counts().is_empty());
    a.api.record_rest_start();
    *state.registered.borrow_mut() = HookValue::Array(vec![(
        Key::Str("general".into()),
        HookValue::Array(vec![
            (Key::Int(0), s("a")),
            (Key::Int(1), HookValue::Int(5)),
            (Key::Int(2), s("a")),
        ]),
    )]);
    a.api.record_rest_end();
    assert_eq!(
        a.api.rest.counts(),
        vec![(Key::Str("general".into()), vec![(Key::Str("a".into()), 2)])]
    );
    a.api.rest.clear();
    assert!(a.api.rest.counts().is_empty());
}
