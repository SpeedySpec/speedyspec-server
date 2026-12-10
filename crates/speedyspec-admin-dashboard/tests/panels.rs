//! The Dashboard's other parts on `GET dashboard` (the reference's `wpAdminGetDashboard.php` cases "Welcome panel",
//! "Screen Options vs classic panel", "help" and "remind later"): the Welcome panel and its `welcome` argument, the
//! admin email reminder, the Screen Options and what the help depends on, with the ports and helpers as fakes.

mod support;

use std::rc::Rc;

use speedyspec_admin::{MemoryPageRegistry, MemoryRouteRegistry};
use speedyspec_admin_contracts::{CapturedOutput, PageRegistry};
use speedyspec_admin_dashboard::{DASHBOARD, dashboard_operations, dashboard_registrar};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_dashboard_contracts::{LayoutColumns, ScreenBoxOption, ScreenBoxes};
use speedyspec_wp_hooks_contracts::HookValue;
use support::fakes::{FakeDashboardSetup, World, call, dashboard_page, s};

/// The fake `time()`.
const NOW: i64 = 1_796_817_600;
/// `3 * DAY_IN_SECONDS`.
const THREE_DAYS: i64 = 259_200;

/// User 1 on a multisite with the three Dashboards registered and allowed to read them; `dashboard` bound.
fn dashboard_world() -> Rc<World> {
    let world = World::with_types();
    world.multisite.set(true);
    allow(&world, &[]);
    for (path, cap) in [
        ("index.php", "read"),
        ("network/index.php", "manage_network"),
        ("user/index.php", "exist"),
    ] {
        world
            .pages
            .register(dashboard_page(path, cap, None))
            .unwrap();
    }
    world.bind(&["dashboard"]);
    Rc::new(world)
}

/// Allows `caps` besides what the Dashboards need.
fn allow(world: &World, caps: &[&str]) {
    let mut all = vec!["read", "manage_network", "exist"];
    all.extend_from_slice(caps);
    world.identity.allow(&all);
}

/// The Welcome panel's conditions: `wp_welcome_panel` hooked, the user may edit theme options.
fn welcome_world() -> Rc<World> {
    let world = dashboard_world();
    hook_welcome(&world, &["wp_welcome_panel"]);
    allow(&world, &["edit_theme_options", "customize"]);
    world
}

fn hook_welcome(world: &World, callbacks: &[&str]) {
    world.helpers.callbacks.borrow_mut().insert(
        "welcome_panel".to_owned(),
        callbacks.iter().map(|c| (*c).to_owned()).collect(),
    );
}

/// `show_welcome_panel` of user 1.
fn set_welcome_meta(world: &World, value: PhpValue) {
    world.meta.set("user", 1, "show_welcome_panel", value);
}

fn option(world: &World, name: &str, value: HookValue) {
    world
        .options
        .values
        .borrow_mut()
        .insert(name.to_owned(), value);
}

/// `GET dashboard` with `query`, as user 1.
fn answer(world: &Rc<World>, query: &[(&str, Value)]) -> Value {
    let (pages, routes) = (MemoryPageRegistry::new(), MemoryRouteRegistry::new());
    dashboard_registrar(world.factory())(&pages, &routes);
    let handler = dashboard_operations(world.factory())
        .into_iter()
        .find(|o| o.spec.name.as_str() == DASHBOARD)
        .expect("the dashboard operation")
        .handler;
    let mut request = call(Value::map(Vec::<(&str, Value)>::new()), query, &[]);
    request.method = RestMethod::Get;
    let reply = handler.handle(&request).expect("the dashboard");
    assert_eq!(reply.status, 200);
    reply.body
}

/// The Dashboard of `context` with `path`.
fn at(world: &Rc<World>, context: &str, path: &str) -> Value {
    answer(world, &[("context", s(context)), ("path", s(path))])
}

fn part(got: &Value, key: &str) -> Value {
    got.get(key)
        .cloned()
        .unwrap_or_else(|| panic!("no {key}: {got:?}"))
}

fn keys(value: &Value) -> Vec<String> {
    match value {
        Value::Map(map) => map.keys().cloned().collect(),
        other => panic!("not a map: {other:?}"),
    }
}

fn output(html: &str) -> CapturedOutput {
    CapturedOutput {
        html: html.to_owned(),
        error: false,
    }
}

fn meta_updates(world: &World) -> Vec<(u64, String, PhpValue)> {
    world
        .meta
        .updates
        .borrow()
        .iter()
        .map(|(_, user, key, value)| (*user, key.clone(), value.clone()))
        .collect()
}

fn calls(world: &World) -> Vec<String> {
    world.dashboard_calls.borrow().clone()
}

// ---- Welcome --------------------------------------------------------------------------------------------------------

/// No `welcome_panel` callback, or a user who may not edit theme options: no panel.
#[test]
fn welcome_null_without_hook_or_cap() {
    let world = dashboard_world();
    allow(&world, &["edit_theme_options"]);
    set_welcome_meta(&world, PhpValue::Int(1));
    assert_eq!(part(&at(&world, "site", ""), "welcome"), Value::Null);

    let world = dashboard_world();
    hook_welcome(&world, &["wp_welcome_panel"]);
    set_welcome_meta(&world, PhpValue::Int(1));
    assert_eq!(part(&at(&world, "site", ""), "welcome"), Value::Null);
    assert!(
        world
            .identity
            .checked()
            .contains(&"edit_theme_options".to_owned())
    );

    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    let welcome = part(&at(&world, "site", ""), "welcome");
    assert_eq!(
        keys(&welcome),
        [
            "visible",
            "displayVersion",
            "isBlockTheme",
            "canCustomize",
            "customizeUrl",
            "html"
        ]
    );
    assert_eq!(welcome.get("visible"), Some(&Value::Bool(true)));
    assert_eq!(welcome.get("isBlockTheme"), Some(&Value::Bool(false)));
    assert_eq!(welcome.get("canCustomize"), Some(&Value::Bool(true)));
    assert_eq!(welcome.get("customizeUrl"), Some(&s("customize.php")));
    assert_eq!(welcome.get("html"), Some(&Value::Null));
}

/// `welcome` is written to `show_welcome_panel` (PHP's `empty()`: `0`, `""` hide) only on the site Dashboard and only
/// when the screen shows its Screen Options, as `WP_Screen::render_meta_boxes_preferences()` handles it.
#[test]
fn welcome_query_writes_meta_only_on_dashboard_with_options() {
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    let got = at(&world, "site", "index.php?welcome=0");
    assert_eq!(
        meta_updates(&world),
        [(1, "show_welcome_panel".to_owned(), PhpValue::Int(0))]
    );
    assert_eq!(
        part(&got, "welcome").get("visible"),
        Some(&Value::Bool(false))
    );

    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(0));
    let got = at(&world, "site", "index.php?welcome=yes");
    assert_eq!(
        meta_updates(&world),
        [(1, "show_welcome_panel".to_owned(), PhpValue::Int(1))]
    );
    assert_eq!(
        part(&got, "welcome").get("visible"),
        Some(&Value::Bool(true))
    );

    // A nested value is a non-empty array: shown.
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(0));
    at(&world, "site", "index.php?welcome[x]=0");
    assert_eq!(
        meta_updates(&world),
        [(1, "show_welcome_panel".to_owned(), PhpValue::Int(1))]
    );

    // Without Screen Options the argument changes nothing.
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    *world.dashboard.show_screen_options.borrow_mut() = Some(Ok(false));
    let got = at(&world, "site", "index.php?welcome=0");
    assert!(meta_updates(&world).is_empty());
    assert_eq!(
        part(&got, "welcome").get("visible"),
        Some(&Value::Bool(true))
    );

    // The user Dashboard is not `dashboard`: nothing written, the Screen Options not asked for it.
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    *world.dashboard.show_screen_options.borrow_mut() = Some(Ok(false));
    let got = at(&world, "user", "index.php?welcome=0");
    assert!(meta_updates(&world).is_empty());
    assert_eq!(
        part(&got, "welcome").get("visible"),
        Some(&Value::Bool(true))
    );

    // No argument: nothing written.
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    at(&world, "site", "");
    assert!(meta_updates(&world).is_empty());
}

/// 0 hides, 1 shows; 2 (a multisite site owner) shows only to the user whose email is the site's `admin_email`.
#[test]
fn welcome_owner_email_rule() {
    let visible = |meta: PhpValue, email: &str| {
        let world = welcome_world();
        set_welcome_meta(&world, meta);
        world
            .helpers
            .emails
            .borrow_mut()
            .insert(1, "owner@example.test".to_owned());
        option(&world, "admin_email", HookValue::Str(email.to_owned()));
        part(&at(&world, "site", ""), "welcome")
            .get("visible")
            .cloned()
    };
    assert_eq!(
        visible(PhpValue::Int(0), "owner@example.test"),
        Some(Value::Bool(false))
    );
    assert_eq!(
        visible(PhpValue::Str(b"1".to_vec()), "someone@example.test"),
        Some(Value::Bool(true))
    );
    assert_eq!(
        visible(PhpValue::Str(b"2".to_vec()), "owner@example.test"),
        Some(Value::Bool(true))
    );
    assert_eq!(
        visible(PhpValue::Int(2), "someone@example.test"),
        Some(Value::Bool(false))
    );
    // Never set: `''`, (int) 0, hidden.
    let world = welcome_world();
    assert_eq!(
        part(&at(&world, "site", ""), "welcome").get("visible"),
        Some(&Value::Bool(false))
    );
}

/// The action's whole HTML (core's callback included) only when a callback besides `wp_welcome_panel()` is hooked;
/// `""` when they print nothing.
#[test]
fn welcome_html_only_for_plugin_callbacks() {
    let world = welcome_world();
    world.classic.actions.borrow_mut().insert(
        "welcome_panel".to_owned(),
        vec![output("<div class=\"welcome-panel-content\"></div>")],
    );
    assert_eq!(
        part(&at(&world, "site", ""), "welcome").get("html"),
        Some(&Value::Null)
    );
    assert!(
        !calls(&world)
            .iter()
            .any(|c| c.starts_with("classic.capture_action:welcome_panel"))
    );

    let world = welcome_world();
    hook_welcome(&world, &["wp_welcome_panel", "acme_welcome"]);
    world.classic.actions.borrow_mut().insert(
        "welcome_panel".to_owned(),
        vec![
            output("<div class=\"welcome-panel-content\"></div>"),
            output("<p class=\"acme-welcome\">Acme</p>"),
        ],
    );
    assert_eq!(
        part(&at(&world, "site", ""), "welcome").get("html"),
        Some(&s(
            "<div class=\"welcome-panel-content\"></div><p class=\"acme-welcome\">Acme</p>"
        ))
    );
    // `_wp_admin_capture_action( 'welcome_panel' )`: nothing skipped.
    assert!(
        calls(&world).contains(&"classic.capture_action:welcome_panel".to_owned()),
        "{:?}",
        calls(&world)
    );

    let world = welcome_world();
    hook_welcome(&world, &["acme_welcome"]);
    assert_eq!(
        part(&at(&world, "site", ""), "welcome").get("html"),
        Some(&s(""))
    );
}

/// `displayVersion` is `wp_get_wp_version()` before its first `-`.
#[test]
fn welcome_display_version_strips_suffix() {
    let world = welcome_world();
    *world.helpers.version.borrow_mut() = Some("7.3-beta2-61234".to_owned());
    world.helpers.block_theme.set(true);
    let welcome = part(&at(&world, "site", ""), "welcome");
    assert_eq!(welcome.get("displayVersion"), Some(&s("7.3")));
    assert_eq!(welcome.get("isBlockTheme"), Some(&Value::Bool(true)));
}

// ---- Remind Later ---------------------------------------------------------------------------------------------------

/// Within a minute of postponing, the notice; after it, none.
#[test]
fn remind_later_within_minute() {
    let remind = |lifespan: i64| {
        let world = dashboard_world();
        option(&world, "admin_email_lifespan", HookValue::Int(lifespan));
        part(
            &at(&world, "site", "index.php?admin_email_remind_later=1"),
            "remindLater",
        )
    };
    assert_eq!(
        remind(NOW + THREE_DAYS),
        Value::map([(
            "message",
            s("The admin email verification page will reappear after 3 days.")
        )])
    );
    // 59 seconds since postponing.
    assert_ne!(remind(NOW + THREE_DAYS - 59), Value::Null);
    // A minute or more.
    assert_eq!(remind(NOW + THREE_DAYS - 60), Value::Null);
    assert_eq!(remind(NOW + THREE_DAYS - 120), Value::Null);
}

/// The interval is `(int) apply_filters( 'admin_email_remind_interval', 3 * DAY_IN_SECONDS )`.
#[test]
fn remind_later_interval_filter() {
    let world = dashboard_world();
    *world.hooks.respond.borrow_mut() = Some(Rc::new(|hook, _| {
        (hook == "admin_email_remind_interval").then(|| s("3600 seconds"))
    }));
    option(
        &world,
        "admin_email_lifespan",
        HookValue::Str((NOW + 3600).to_string()),
    );
    let got = at(&world, "site", "index.php?admin_email_remind_later=1");
    assert_eq!(
        part(&got, "remindLater"),
        Value::map([(
            "message",
            s("The admin email verification page will reappear after 1 hour.")
        )])
    );
    let fired = world.hooks.calls.borrow();
    let interval: Vec<_> = fired
        .iter()
        .filter(|(hook, _)| hook == "admin_email_remind_interval")
        .collect();
    assert_eq!(interval.len(), 1);
    assert_eq!(interval[0].1, [Value::Int(THREE_DAYS)]);
}

/// Without a non-empty `admin_email_remind_later`, no notice and nothing asked.
#[test]
fn remind_later_absent_null() {
    for path in [
        "",
        "index.php?admin_email_remind_later=0",
        "index.php?admin_email_remind_later=",
    ] {
        let world = dashboard_world();
        option(
            &world,
            "admin_email_lifespan",
            HookValue::Int(NOW + THREE_DAYS),
        );
        assert_eq!(
            part(&at(&world, "site", path), "remindLater"),
            Value::Null,
            "{path}"
        );
        assert!(
            !world
                .hooks
                .filters
                .borrow()
                .contains(&"admin_email_remind_interval".to_owned())
        );
    }
}

// ---- Screen Options -------------------------------------------------------------------------------------------------

fn box_option(id: &str, title: &str, hidden: bool) -> ScreenBoxOption {
    ScreenBoxOption {
        id: id.to_owned(),
        title: title.to_owned(),
        hidden,
    }
}

fn screen_boxes(world: &World, options: Vec<ScreenBoxOption>) {
    *world.dashboard.screen_boxes.borrow_mut() = Some(Ok(ScreenBoxes {
        registered: true,
        any: !options.is_empty(),
        options,
    }));
}

fn items(got: &Value) -> Vec<Value> {
    match part(got, "screenOptions")
        .get("sections")
        .and_then(|sections| match sections {
            Value::List(sections) => sections.first().cloned(),
            _ => None,
        })
        .and_then(|section| section.get("items").cloned())
    {
        Some(Value::List(items)) => items,
        other => panic!("no items: {other:?}"),
    }
}

fn item(id: &str, label: &str, checked: bool) -> Value {
    Value::map([
        ("id", s(id)),
        ("label", s(label)),
        ("checked", Value::Bool(checked)),
    ])
}

/// A box the user hid is unchecked.
#[test]
fn screen_options_hidden_box_unchecked() {
    let world = dashboard_world();
    screen_boxes(
        &world,
        vec![
            box_option("dashboard_activity", "Activity", true),
            box_option("dashboard_quick_press", "Quick Draft", false),
        ],
    );
    let got = at(&world, "site", "");
    assert_eq!(
        items(&got),
        [
            item("dashboard_activity", "Activity", false),
            item("dashboard_quick_press", "Quick Draft", true),
        ]
    );
    let options = part(&got, "screenOptions");
    assert_eq!(keys(&options), ["sections", "reordering", "columns"]);
    assert_eq!(options.get("reordering"), Some(&Value::Bool(true)));
    assert_eq!(options.get("columns"), Some(&Value::Null));
    let section = match options.get("sections") {
        Some(Value::List(sections)) => sections[0].clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(keys(&section), ["id", "legend", "description", "items"]);
    assert_eq!(section.get("id"), Some(&s("metabox-prefs")));
    assert_eq!(section.get("legend"), Some(&s("Screen elements")));
}

/// The submit boxes cannot be hidden, and a box without a title is not listed.
#[test]
fn screen_options_skips_submitdiv() {
    let world = dashboard_world();
    screen_boxes(
        &world,
        vec![
            box_option("submitdiv", "Publish", false),
            box_option("linksubmitdiv", "Save", false),
            box_option("untitled", "", false),
            box_option("zero", "0", false),
            box_option("acme", "Acme", false),
        ],
    );
    assert_eq!(items(&at(&world, "site", "")), [item("acme", "Acme", true)]);
}

/// The label is the title (or `__widget_basename`) without its `hide-if-js` parts, tags stripped and character
/// references decoded; the HTML processor runs only when the title names `hide-if-js`.
#[test]
fn screen_options_basename_label() {
    let world = dashboard_world();
    screen_boxes(
        &world,
        vec![
            box_option(
                "dashboard_quick_press",
                "<span class=\"hide-if-no-js\">Quick Draft</span> <span class=\"hide-if-js\">Your Recent Drafts</span>",
                false,
            ),
            box_option("acme", "<b>Acme &amp; Co</b>", false),
        ],
    );
    assert_eq!(
        items(&at(&world, "site", "")),
        [
            item("dashboard_quick_press", "Quick Draft", true),
            item("acme", "Acme & Co", true),
        ]
    );
    assert_eq!(world.helpers.hide_if_js.borrow().len(), 1);
}

/// On the site Dashboard, with the Welcome panel's conditions, its checkbox comes after the boxes, checked by the
/// same rule as the panel; not on the user Dashboard, nor without the panel.
#[test]
fn screen_options_welcome_item_after_boxes() {
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    assert_eq!(
        items(&at(&world, "site", "")),
        [
            item("acme", "Acme", true),
            item("wp_welcome_panel", "Welcome", true)
        ]
    );

    // `welcome=0` is written first, so the checkbox shows it.
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    assert_eq!(
        items(&at(&world, "site", "index.php?welcome=0")).last(),
        Some(&item("wp_welcome_panel", "Welcome", false))
    );

    // 2 and not the admin email: unchecked.
    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(2));
    option(
        &world,
        "admin_email",
        HookValue::Str("x@example.test".to_owned()),
    );
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    assert_eq!(
        items(&at(&world, "site", "")).last(),
        Some(&item("wp_welcome_panel", "Welcome", false))
    );

    let world = welcome_world();
    set_welcome_meta(&world, PhpValue::Int(1));
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    assert_eq!(items(&at(&world, "user", "")), [item("acme", "Acme", true)]);

    let world = dashboard_world();
    allow(&world, &["edit_theme_options"]);
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    assert_eq!(items(&at(&world, "site", "")), [item("acme", "Acme", true)]);
}

const TWO_SENTENCES: &str = "Some screen elements can be shown or hidden by using the checkboxes. Expand or collapse \
the elements by clicking on their headings, and arrange them by dragging their headings or by clicking on the up and \
down arrows.";

/// The third sentence, and `reordering`, only when the screen has a box; `sections` empty when it has none
/// registered; `columns` with the Layout choices.
#[test]
fn screen_options_description_third_sentence() {
    let description = |got: &Value| match part(got, "screenOptions").get("sections") {
        Some(Value::List(sections)) => sections[0].get("description").cloned(),
        other => panic!("{other:?}"),
    };

    let world = dashboard_world();
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    assert_eq!(
        description(&at(&world, "site", "")),
        Some(s(&format!(
            "{TWO_SENTENCES} Use the setting below to control whether screen elements can be rearranged."
        )))
    );

    // Registered, but no box: two sentences, no reordering.
    let world = dashboard_world();
    screen_boxes(&world, Vec::new());
    let got = at(&world, "site", "");
    assert_eq!(description(&got), Some(s(TWO_SENTENCES)));
    assert_eq!(items(&got), Vec::<Value>::new());
    assert_eq!(
        part(&got, "screenOptions").get("reordering"),
        Some(&Value::Null)
    );

    // Nothing registered: no section.
    let world = dashboard_world();
    *world.dashboard.columns.borrow_mut() = Some(Ok(Some(LayoutColumns { max: 2, default: 1 })));
    let options = part(&at(&world, "site", ""), "screenOptions");
    assert_eq!(options.get("sections"), Some(&Value::List(Vec::new())));
    assert_eq!(options.get("reordering"), Some(&Value::Null));
    let columns = options.get("columns").cloned().expect("columns");
    assert_eq!(keys(&columns), ["value", "choices"]);
    assert_eq!(columns.get("value"), Some(&Value::Int(1)));
}

/// `screen_options_show_screen` false: no Screen Options; a failure: none either.
#[test]
fn screen_options_not_shown_null() {
    let world = dashboard_world();
    screen_boxes(&world, vec![box_option("acme", "Acme", false)]);
    *world.dashboard.show_screen_options.borrow_mut() = Some(Ok(false));
    assert_eq!(part(&at(&world, "site", ""), "screenOptions"), Value::Null);
    assert!(
        !calls(&world)
            .iter()
            .any(|c| c.starts_with("setup.screen_boxes"))
    );

    let world = dashboard_world();
    *world.dashboard.screen_boxes.borrow_mut() = Some(Err(FakeDashboardSetup::failure("boxes")));
    assert_eq!(part(&at(&world, "site", ""), "screenOptions"), Value::Null);
}

// ---- Help -----------------------------------------------------------------------------------------------------------

/// The network Dashboard's help depends on nothing.
#[test]
fn help_network_set_only() {
    let world = dashboard_world();
    let got = at(&world, "network", "");
    assert_eq!(part(&got, "help"), Value::map([("set", s("network"))]));
    assert!(!calls(&world).contains(&"setup.has_received_comments".to_owned()));
}

/// The site and user Dashboards: which boxes the Content tab lists, and the version's page.
#[test]
fn help_site_flags() {
    let world = dashboard_world();
    allow(
        &world,
        &[
            "edit_theme_options",
            "view_site_health_checks",
            "edit_posts",
        ],
    );
    *world.dashboard.received_comments.borrow_mut() = Some(Ok(true));
    let help = part(&at(&world, "site", ""), "help");
    assert_eq!(
        help,
        Value::map([
            ("set", s("site")),
            ("welcome", Value::Bool(true)),
            ("siteHealth", Value::Bool(true)),
            ("glance", Value::Bool(true)),
            ("comments", Value::Bool(true)),
            ("quickDraft", Value::Bool(true)),
            ("version", s("7.3")),
            (
                "versionUrl",
                s("https://wordpress.org/documentation/wordpress-version/version-7.3/")
            ),
        ])
    );

    // The user Dashboard is not the blog admin: no Quick Draft.
    let world = dashboard_world();
    allow(&world, &["edit_posts"]);
    let help = part(&at(&world, "user", ""), "help");
    assert_eq!(help.get("set"), Some(&s("site")));
    assert_eq!(help.get("glance"), Some(&Value::Bool(true)));
    assert_eq!(help.get("quickDraft"), Some(&Value::Bool(false)));
    assert_eq!(help.get("welcome"), Some(&Value::Bool(false)));
    assert_eq!(help.get("siteHealth"), Some(&Value::Bool(false)));
    assert_eq!(help.get("comments"), Some(&Value::Bool(false)));

    // `_wp_dashboard_has_received_comments()` failing: the help's fallback, `{}`.
    let world = dashboard_world();
    *world.dashboard.received_comments.borrow_mut() =
        Some(Err(FakeDashboardSetup::failure("comments")));
    assert_eq!(
        part(&at(&world, "site", ""), "help"),
        Value::map(Vec::<(&str, Value)>::new())
    );
}

/// A development version has no documentation page.
#[test]
fn help_rc_has_no_version_url() {
    for version in ["7.3-RC1", "7.3-beta2", "7.4-alpha-61000"] {
        let world = dashboard_world();
        *world.helpers.version.borrow_mut() = Some(version.to_owned());
        let help = part(&at(&world, "site", ""), "help");
        assert_eq!(help.get("version"), Some(&s(version)));
        assert_eq!(help.get("versionUrl"), Some(&Value::Null), "{version}");
    }
    // The match is case-sensitive, as the reference's `/alpha|beta|RC/`.
    let world = dashboard_world();
    *world.helpers.version.borrow_mut() = Some("7.3-rc1".to_owned());
    let help = part(&at(&world, "site", ""), "help");
    assert_eq!(
        help.get("versionUrl"),
        Some(&s(
            "https://wordpress.org/documentation/wordpress-version/version-7.3-rc1/"
        ))
    );
}
