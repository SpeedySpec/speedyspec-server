//! The plugin screen posts (`POST screens/{page}`) over fakes for every port: the form posted to the page itself
//! (re-rendered with it as `$_POST`), to `admin-post.php`, to an action outside the site's `wp-admin/`, with the nonces
//! area unbound, and the superglobals put back after.

#[path = "support/i18n.rs"]
mod i18n_support;
#[path = "support/meta.rs"]
mod meta_support;
#[path = "support/post.rs"]
mod post_support;

use post_support::{Callback, HOOK, World, take_log, text};
use speedyspec_admin_contracts::FormPost;
use speedyspec_admin_shell::{PageTarget, PostTarget, SCREENS_POST, ScreenRun, shell_operations};
use speedyspec_operation_contracts::{Kind, Value};
use speedyspec_wp_hooks_contracts::HookValue;
use std::collections::BTreeMap;
use std::rc::Rc;

#[test]
fn page_target_sees_post_on_admin_init() {
    let world = World::new();
    world.on(
        "admin_init",
        vec![Callback::SavesPost {
            field: "acme_color",
            option: "acme_color",
        }],
    );
    world.on(HOOK, vec![Callback::PrintsOption("acme_color")]);
    let reply = world.post("acme", Some(7), Some(""), &[], "acme_color=%23abcdef");
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        world.options.stored("acme_color"),
        Some(HookValue::Str("#abcdef".into()))
    );
    // The re-render shows what admin_init saved.
    assert_eq!(text(&reply.body, "body"), "#abcdef");
    assert_eq!(text(&reply.body, "screen"), HOOK);
    // The page's own URL as the action is the same target.
    let reply = world.post(
        "acme",
        Some(7),
        Some("admin.php?page=acme"),
        &[],
        "acme_color=%23123",
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "body"), "#123");
}

#[test]
fn request_has_get_and_post() {
    let world = World::new();
    world.on(HOOK, vec![Callback::PrintsRequest]);
    // A form with no action posts to the page it is on: the request's query is its $_GET.
    let reply = world.post(
        "acme",
        Some(7),
        None,
        &[("tab", "colors")],
        "a=1&b%5B%5D=x+y",
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(
        text(&reply.body, "body"),
        "GET page=acme;tab=colors POST a=1;b[]=x y"
    );
    let entered = world.classic.entered.borrow();
    let (entry, post) = entered.last().unwrap();
    assert_eq!(entry.pagenow.as_deref(), Some("admin.php"));
    assert_eq!(
        post.as_ref().unwrap(),
        &FormPost {
            fields: vec![("a".into(), "1".into()), ("b[]".into(), "x y".into())],
            query: BTreeMap::from([("tab".into(), "colors".into())]),
        }
    );
    drop(entered);
    // A form whose action names the page: the action URL's query is its $_GET.
    let reply = world.post(
        "acme",
        Some(7),
        Some("https://site.test/wp-admin/admin.php?page=acme&tab=fonts"),
        &[("tab", "colors")],
        "a=2",
    );
    assert_eq!(
        text(&reply.body, "body"),
        "GET page=acme;tab=fonts POST a=2"
    );
}

#[test]
fn admin_post_action_fires_and_redirects() {
    let world = World::new();
    world.on("admin_init", vec![Callback::Prints("")]);
    world.on(
        "admin_post_acme_save",
        vec![
            Callback::SavesPost {
                field: "acme_color",
                option: "acme_color",
            },
            Callback::Redirects(
                "https://site.test/wp-admin/admin.php?page=acme&saved=1",
                302,
            ),
        ],
    );
    let reply = world.post(
        "acme",
        Some(7),
        Some("admin-post.php"),
        &[],
        "action=acme_save&acme_color=%23fff",
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "redirect"), "admin.php?page=acme&saved=1");
    assert_eq!(reply.body.get("location"), Some(&Value::Null));
    assert_eq!(
        world.options.stored("acme_color"),
        Some(HookValue::Str("#fff".into()))
    );
    let log = take_log();
    assert_eq!(World::fired(&log), ["admin_init", "admin_post_acme_save"]);
    // admin-post.php has no screen.
    assert!(!log.iter().any(|l| l == "fire current_screen"), "{log:?}");
    assert!(log.contains(&"enter admin-post".to_owned()), "{log:?}");

    // A handler that returns: 204.
    world.on("admin_post_acme_quiet", vec![Callback::Prints("ignored")]);
    let reply = world.post(
        "acme",
        Some(7),
        Some("/wp-admin/admin-post.php"),
        &[],
        "action=acme_quiet",
    );
    assert_eq!(reply.status, 204, "{:?}", reply.body);
    assert_eq!(reply.body, Value::Null);

    // An action nothing handles: wp_die( '', 400 ).
    let reply = world.post(
        "acme",
        Some(7),
        Some("admin-post.php"),
        &[],
        "action=nobody",
    );
    assert_eq!(reply.status, 400, "{:?}", reply.body);
    assert_eq!(text(&reply.body, "code"), "wp_die");

    // No action: admin_post.
    world.on("admin_post", vec![Callback::Prints("")]);
    take_log();
    let reply = world.post("acme", Some(7), Some("admin-post.php"), &[], "");
    assert_eq!(reply.status, 204);
    assert_eq!(World::fired(&take_log()), ["admin_init", "admin_post"]);
}

#[test]
fn admin_post_nopriv_when_signed_out() {
    let world = World::new();
    world.on("admin_post_acme_save", vec![Callback::Prints("")]);
    world.on(
        "admin_post_nopriv_acme_save",
        vec![Callback::Redirects("https://elsewhere.test/thanks", 303)],
    );
    let reply = world.post(
        "acme",
        None,
        Some("admin-post.php"),
        &[],
        "action=acme_save",
    );
    assert_eq!(reply.status, 200, "{:?}", reply.body);
    // Not an allowed host: the admin, as wp_admin_redirect_target() falls back.
    assert_eq!(text(&reply.body, "redirect"), "");
    assert_eq!(
        World::fired(&take_log()),
        ["admin_init", "admin_post_nopriv_acme_save"]
    );
    // admin_init fires once per request.
    world.helpers.admin_init_owed.set(false);
    world.on("admin_post_nopriv", vec![Callback::Prints("")]);
    world.post("acme", None, Some("admin-post.php"), &[], "");
    assert_eq!(World::fired(&take_log()), ["admin_post_nopriv"]);
}

#[test]
fn admin_post_exit_answers_no_content() {
    let world = World::new();
    world.on("admin_post_acme_save", vec![Callback::Exits]);
    let reply = world.post(
        "acme",
        Some(7),
        Some("admin-post.php"),
        &[],
        "action=acme_save",
    );
    // The script is ending: the exit answer is the response.
    assert_eq!(reply.status, 204);
    assert_eq!(world.exit_body(), (204, Value::Null));
}

/// With an admin base in effect `admin_url()` is the static admin's, but `admin_url( 'admin-post.php' )` stays on the
/// site: a form posting there (or to the site's own `wp-admin/`) is accepted; anything outside both is still refused.
#[test]
fn site_admin_actions_accepted_under_an_admin_base() {
    let world = World::new();
    *world.helpers.admin_base.borrow_mut() = Some("https://admin.example/app/".into());
    world.on("admin_init", vec![Callback::Prints("")]);
    world.on("admin_post_acme_quiet", vec![Callback::Prints("ignored")]);
    for action in [
        "https://site.test/wp-admin/admin-post.php",
        "https://site.test/wp-admin/admin-post.php?x=1",
        "http://site.test/wp-admin/admin-post.php",
        "https://admin.example/app/admin-post.php",
    ] {
        let reply = world.post("acme", Some(7), Some(action), &[], "action=acme_quiet");
        assert_eq!(reply.status, 204, "{action}: {:?}", reply.body);
    }
    for action in [
        "https://site.test/other/admin-post.php",
        "https://site.test/admin-post.php",
        "https://elsewhere.test/wp-admin/admin-post.php",
        "https://admin.example/elsewhere/admin-post.php",
        "https://site.test/wp-admin/../wp-login.php",
    ] {
        let reply = world.post("acme", Some(7), Some(action), &[], "action=acme_quiet");
        assert_eq!(reply.status, 400, "{action}: {:?}", reply.body);
        assert_eq!(text(&reply.body, "code"), "ss_admin_invalid_action");
    }
}

#[test]
fn foreign_action_url_400() {
    let world = World::new();
    world.on(HOOK, vec![Callback::Prints("ran")]);
    for action in [
        "https://elsewhere.test/wp-admin/options.php",
        "//elsewhere.test/wp-admin/admin-post.php",
        "/wp-login.php",
        "https://site.test/wp-admin/../wp-login.php",
        "https://site.test/wp-admin/network/settings.php",
        "admin.php?page=other",
        "edit.php",
        "javascript:alert(1)",
        "options.php\\x",
    ] {
        let reply = world.post("acme", Some(7), Some(action), &[], "a=1");
        assert_eq!(reply.status, 400, "{action}: {:?}", reply.body);
        assert_eq!(text(&reply.body, "code"), "ss_admin_invalid_action");
    }
    // Nothing ran.
    assert!(world.classic.entered.borrow().is_empty());
}

#[test]
fn nonces_unbound_501() {
    let world = World::new();
    world.nonces_bound.set(false);
    world.on(HOOK, vec![Callback::Prints("ran")]);
    world.on("admin_post_acme_save", vec![Callback::Prints("")]);
    for action in [None, Some("admin-post.php"), Some("options.php")] {
        let reply = world.post(
            "acme",
            Some(7),
            action,
            &[],
            "action=acme_save&option_page=acme",
        );
        assert_eq!(reply.status, 501, "{action:?}: {:?}", reply.body);
        let data = reply.body.get("data").unwrap();
        assert_eq!(text(data, "area"), "nonces");
    }
    // Nothing ran.
    assert!(world.classic.entered.borrow().is_empty());
    assert!(World::fired(&take_log()).is_empty());
}

#[test]
fn superglobals_restored_after_post() {
    let world = World::new();
    world.on(HOOK, vec![Callback::PrintsRequest]);
    world.post("acme", Some(7), None, &[], "a=1");
    assert!(world.classic.request.borrow().is_none());
    let log = take_log();
    let at = |what: &str| log.iter().position(|l| l == what).unwrap();
    assert!(at("scope restored") < at("globals restored"));

    world.on("admin_post_x", vec![Callback::Redirects("/wp-admin/", 302)]);
    world.post("acme", Some(7), Some("admin-post.php"), &[], "action=x");
    assert!(world.classic.request.borrow().is_none());
    assert!(take_log().contains(&"scope restored".to_owned()));

    world.settings.allowed.borrow_mut().clear();
    world.post(
        "acme",
        Some(7),
        Some("options.php"),
        &[],
        "option_page=acme&action=update&_wpnonce=nonce-acme-options",
    );
    assert!(world.classic.request.borrow().is_none());
    let log = take_log();
    assert!(
        log.contains(&"snapshot [\"wp_settings_errors\"]".to_owned()),
        "{log:?}"
    );
    assert!(log.contains(&"globals restored".to_owned()), "{log:?}");
}

#[test]
fn signed_out_page_post_401() {
    let world = World::new();
    world.on(HOOK, vec![Callback::Prints("ran")]);
    let reply = world.post("acme", None, None, &[], "a=1");
    assert_eq!(reply.status, 401, "{:?}", reply.body);
    let reply = world.post("acme", None, Some("options.php"), &[], "a=1");
    assert_eq!(reply.status, 401, "{:?}", reply.body);
    assert!(world.classic.entered.borrow().is_empty());
}

#[test]
fn page_target_is_the_strategy() {
    let world = World::new();
    world.on(HOOK, vec![Callback::PrintsRequest]);
    let ports = world.ports();
    let run = ScreenRun::new(&ports, Some(7));
    let reply = PageTarget.post(
        &run,
        "acme",
        FormPost {
            fields: vec![("k".into(), "v".into())],
            query: BTreeMap::new(),
        },
    );
    assert_eq!(text(&reply.body, "body"), "GET page=acme POST k=v");
}

#[test]
fn operation_contract() {
    let world = World::new();
    let w = Rc::clone(&world);
    let operation = shell_operations(Rc::new(move || w.ports()))
        .into_iter()
        .find(|o| o.spec.name.as_str() == SCREENS_POST)
        .expect("the operation");
    assert_eq!(operation.spec.kind, Kind::Command);
    assert!(!operation.spec.idempotent);
    assert_eq!(
        operation.spec.transports,
        Some(["rest".to_owned()].into_iter().collect())
    );
    assert_eq!(operation.route.as_str(), SCREENS_POST);
}

#[test]
fn screen_unbound_admin_post_still_runs() {
    let world = World::new();
    world.classic.unbound.set(true);
    world.on("admin_post_nopriv_acme_save", vec![Callback::Prints("")]);
    world.on(HOOK, vec![Callback::Prints("ran")]);
    // admin-post.php sets no screen: it runs without the screen area.
    let reply = world.post(
        "acme",
        None,
        Some("admin-post.php"),
        &[],
        "action=acme_save",
    );
    assert_eq!(reply.status, 204, "{:?}", reply.body);
    assert_eq!(
        World::fired(&take_log()),
        ["admin_init", "admin_post_nopriv_acme_save"]
    );
    // The page and options.php need a screen: 501, and the form is not processed.
    for action in [None, Some("options.php")] {
        let reply = world.post(
            "acme",
            Some(7),
            action,
            &[],
            "option_page=acme&action=update&_wpnonce=nonce-acme-options&acme_color=%23fff",
        );
        assert_eq!(reply.status, 501, "{action:?}: {:?}", reply.body);
        assert_eq!(text(reply.body.get("data").unwrap(), "area"), "screen");
    }
    assert_eq!(world.options.stored("acme_color"), None);
    // Refused before the environment is entered: nothing of the page or options.php ran, not even admin_init.
    let log = take_log();
    assert!(World::fired(&log).is_empty(), "{log:?}");
    assert!(!log.iter().any(|l| l.starts_with("enter ")), "{log:?}");
}
