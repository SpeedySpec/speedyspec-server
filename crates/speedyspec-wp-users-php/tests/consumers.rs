//! The consumers' users ports are the native adapters once the users area registers: posts' `Users`
//! (`NativePostUsers`), query's `Users` (`NativeQueryUsers`) and the operation contracts' `Identity`
//! (`NativeIdentity`, reached through `IdentityProxy`). Each resolves the users ports on every call, so a PHP binding
//! at a users key, or at the consumer's own key, is seen; a callback's exception reaches PHP (the same object through
//! posts, the same class and message through query) or denies (identity), and nothing stays parked for the next
//! native. Booted as the runtime boots them: posts, query, options, taxonomy, users.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

use std::cell::Cell;
use std::rc::Rc;

use speedyspec_container::Container;
use speedyspec_operation_contracts::{Identity, Value as Neutral};
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_posts_contracts::Users as PostUsers;
use speedyspec_wp_query_contracts::{USERS as QUERY_USERS, Users as QueryUsers};
use speedyspec_wp_users_php::{IdentityProxy, POST_USERS};

/// The fixture's id of a user label, as PHP code.
fn id(label: &str) -> String {
    format!("$GLOBALS['speedyspec_compat_users_ids']['user:{label}']")
}

/// A fallback that records its calls and answers `answer`.
struct Recording {
    calls: Cell<usize>,
    answer: bool,
}

impl Identity for Recording {
    fn can(&self, _: Option<u64>, _: &str, _: &[Neutral]) -> bool {
        self.calls.set(self.calls.get() + 1);
        self.answer
    }
}

/// A PHP `CurrentUser` that answers user 4242, logged in, with no capability.
const BOUND_CURRENT: &str = r#"
final class Guide_Current implements SpeedySpec\WpUsers\CurrentUser {
    public function current() { return new WP_User(); }
    public function id() { return 4242; }
    public function logged_in() { return true; }
    public function set($id, $name) { return new WP_User(); }
    public function can($capability, $args) { return false; }
    public function can_for_site($site, $capability, $args) { return true; }
}
SpeedySpec\Container\Container::getInstance()->bind('SpeedySpec\WpUsers\CurrentUser', fn () => new Guide_Current(), true);
"#;

fn main() {
    let Some(url) = support::mysql("users_consumers") else {
        return;
    };
    let booted = support::boot_with_query(&url);
    let php = &booted.php;
    let container = &booted.container;
    let root = support::prepared_with_query();
    let setup = support::area_fixture_code("users-current", &root, false);
    let mut failures = 0;
    let (admin, ed, sub) = (id("admin"), id("ed"), id("sub"));
    let start = |code: &str| {
        php.restart_request().unwrap();
        php.eval("speedyspec://users/setup", &setup).unwrap();
        php.eval("speedyspec://users/case", code)
    };
    let fixture_id = |label: &str| -> i64 {
        match php.eval("speedyspec://users/id", &format!("return {};", id(label))) {
            Ok(speedyspec_php_ext::Value::Int(i)) => i,
            other => panic!("the fixture has no {label}: {other:?}"),
        }
    };

    // posts' port: the current user's id, logged in and capabilities; then a PHP CurrentUser bound at its key, which
    // only a native adapter reaches (posts' PHP adapter asks PHP's functions, which ask the pluggables).
    let posts = || {
        container
            .make_port::<dyn PostUsers>(POST_USERS)
            .expect("bound")
    };
    start(&format!("wp_set_current_user({admin}); return true;")).unwrap();
    let admin_id = fixture_id("admin");
    let port = posts();
    let edit_posts = PhpValue::Str(b"edit_posts".to_vec());
    let answers = (
        port.get_current_user_id().ok(),
        port.is_user_logged_in().ok(),
        port.current_user_can(&edit_posts, &[]).ok(),
    );
    php.eval(
        "speedyspec://users/sub",
        &format!("wp_set_current_user({sub}); return true;"),
    )
    .unwrap();
    let sub_can = port.current_user_can(&edit_posts, &[]).ok();
    php.eval(
        "speedyspec://users/bind",
        &format!("{BOUND_CURRENT} return true;"),
    )
    .unwrap();
    let bound = posts().get_current_user_id().ok();
    support::check(
        &mut failures,
        "posts_port_is_native",
        answers == (Some(admin_id as u64), Some(true), Some(true))
            && sub_can == Some(false)
            && bound == Some(4242),
        (answers, sub_can, bound),
    );

    // query's port: WP_Query's private-status clause for an administrator, a subscriber and nobody (L2774-L2778),
    // then a PHP CurrentUser bound at its key.
    support::yes(
        php,
        &setup,
        &mut failures,
        "query_port_is_native",
        &format!(
            "$sql = function () {{ return (new WP_Query(array('post_type' => 'post')))->request; }}; \
             wp_set_current_user({admin}); $as_admin = $sql(); \
             wp_set_current_user({sub}); $as_sub = $sql(); \
             wp_set_current_user(0); $nobody = $sql(); \
             wp_set_current_user({admin}); \
             {bind} \
             $bound = $sql(); \
             $own = \"OR (wp_posts.post_author = %d AND wp_posts.post_status = 'private')\"; \
             return str_contains($as_admin, \" \\nOR wp_posts.post_status = 'private'\") \
                 && str_contains($as_sub, sprintf($own, {sub})) && !str_contains($as_sub, \"\\nOR wp_posts.post_status = 'private'\") \
                 && !str_contains($nobody, 'private') \
                 && str_contains($bound, sprintf($own, 4242));",
            bind = BOUND_CURRENT
        ),
    );

    // query's get_user_by() and get_userdata() answer the user by value, equal to PHP's own, private site_id included.
    start("return true;").unwrap();
    let ed_id = fixture_id("ed");
    let query = container
        .make_port::<dyn QueryUsers>(QUERY_USERS)
        .expect("bound");
    let by_slug = query.get_user_by(b"slug", &PhpValue::Str(b"ed".to_vec()));
    let by_id = query.get_userdata(&PhpValue::Int(ed_id));
    let own = php.eval(
        "speedyspec://users/own",
        "return serialize(get_user_by('slug', 'ed'));",
    );
    let own = match own {
        Ok(speedyspec_php_ext::Value::Str(text)) => {
            speedyspec_php_serialize::unserialize(text.as_bytes()).ok()
        }
        _ => None,
    };
    let missing = query.get_user_by(b"slug", &PhpValue::Str(b"nobody-at-all".to_vec()));
    support::check(
        &mut failures,
        "query_user_objects_by_value",
        own.is_some()
            && matches!(&by_slug, Ok(v) if Some(v) == own.as_ref())
            && matches!(&by_id, Ok(v) if Some(v) == own.as_ref())
            && matches!(missing, Ok(PhpValue::Bool(false))),
        (&by_slug, &own),
    );

    // The operation contracts' Identity, through IdentityProxy.
    start("return true;").unwrap();
    let fallback = Rc::new(Recording {
        calls: Cell::new(0),
        answer: false,
    });
    let proxy = IdentityProxy::new(container, fallback.clone());
    let sub_id = fixture_id("sub");
    let admin_can = proxy.can(Some(admin_id as u64), "manage_options", &[]);
    let sub_cannot = !proxy.can(Some(sub_id as u64), "manage_options", &[]);
    let anonymous = !proxy.can(None, "read", &[]);
    let edit_ed = proxy.can(Some(admin_id as u64), "edit_user", &[Neutral::Int(ed_id)]);
    support::check(
        &mut failures,
        "identity_is_native",
        admin_can && sub_cannot && anonymous && edit_ed && fallback.calls.get() == 0,
        (
            admin_can,
            sub_cannot,
            anonymous,
            edit_ed,
            fallback.calls.get(),
        ),
    );

    let empty = Rc::new(Container::new());
    let fallback = Rc::new(Recording {
        calls: Cell::new(0),
        answer: true,
    });
    let alone = IdentityProxy::new(&empty, fallback.clone());
    let answered = alone.can(Some(1), "read", &[]);
    support::check(
        &mut failures,
        "identity_falls_back",
        answered && fallback.calls.get() == 1,
        fallback.calls.get(),
    );

    start(
        "final class Guide_Identity implements SpeedySpec\\WpUsers\\Identity { public static $seen = array(); \
             public function can($user, $capability, $args) { self::$seen[] = array($user, $capability, $args); return 'guide_cap' === $capability; } } \
         SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\Identity', fn () => new Guide_Identity(), true); \
         return true;",
    )
    .unwrap();
    let fallback = Rc::new(Recording {
        calls: Cell::new(0),
        answer: false,
    });
    let proxy = IdentityProxy::new(container, fallback.clone());
    let yes = proxy.can(
        Some(sub_id as u64),
        "guide_cap",
        &[Neutral::String("x".into())],
    );
    let no = proxy.can(Some(admin_id as u64), "manage_options", &[]);
    let seen = php.eval(
        "speedyspec://users/seen",
        &format!(
            "return array(array({sub}, 'guide_cap', array('x')), array({admin}, 'manage_options', array())) === Guide_Identity::$seen;"
        ),
    );
    support::check(
        &mut failures,
        "identity_rebinding",
        yes && !no
            && fallback.calls.get() == 0
            && matches!(seen, Ok(speedyspec_php_ext::Value::Bool(true))),
        (yes, no, seen),
    );

    // The spec's first replacement test: a PHP implementation of a consumer's own Users twin, bound after the users
    // area registered, is what that consumer's use cases reach.
    support::yes(
        php,
        &setup,
        &mut failures,
        "consumer_rebinding",
        &format!(
            "final class Guide_Post_Users implements SpeedySpec\\WpPosts\\Users {{ \
                 public function is_user_logged_in() {{ return true; }} \
                 public function get_current_user_id() {{ return {ed}; }} \
                 public function current_user_can($capability, $args) {{ return true; }} }} \
             final class Guide_Query_Users implements SpeedySpec\\WpQuery\\Users {{ \
                 public function is_user_logged_in() {{ return true; }} \
                 public function get_current_user_id() {{ return {sub}; }} \
                 public function current_user_can($capability, $args) {{ return false; }} \
                 public function get_user_by($field, $value) {{ return false; }} \
                 public function get_userdata($user_id) {{ return false; }} }} \
             wp_set_current_user({admin}); \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpPosts\\Users', fn () => new Guide_Post_Users(), true); \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpQuery\\Users', fn () => new Guide_Query_Users(), true); \
             $post = wp_insert_post(array('post_title' => 'Bound', 'post_content' => '', 'post_status' => 'draft')); \
             $request = (new WP_Query(array('post_type' => 'post')))->request; \
             return {ed} === (int) get_post($post)->post_author \
                 && str_contains($request, sprintf(\"OR (wp_posts.post_author = %d AND wp_posts.post_status = 'private')\", {sub}));"
        ),
    );

    // A PHP CurrentUserGetter is the user posts' and query's ports see (Review Focus 5).
    start(&format!(
        "final class Guide_Getter implements SpeedySpec\\WpUsers\\CurrentUserGetter {{ \
             public function wp_get_current_user() {{ return new WP_User({ed}); }} }} \
         wp_set_current_user(0); \
         SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\CurrentUserGetter', fn () => new Guide_Getter(), true); \
         return true;"
    ))
    .unwrap();
    let posts_id = posts().get_current_user_id().ok();
    let query_id = container
        .make_port::<dyn QueryUsers>(QUERY_USERS)
        .expect("bound")
        .get_current_user_id()
        .ok();
    support::check(
        &mut failures,
        "getter_rebinding_reaches_consumers",
        posts_id == Some(ed_id as u64) && query_id == Some(ed_id as u64),
        (posts_id, query_id),
    );

    // Review Focus 3: an exception from a user_has_cap callback through each consumer, and the next native runs
    // normally after it.
    let thrower = "class Guide_Thrown extends RuntimeException {} \
         function guide_throw($allcaps) { $GLOBALS['guide_thrown'] = new Guide_Thrown('from user_has_cap'); throw $GLOBALS['guide_thrown']; } ";
    support::yes(
        php,
        &setup,
        &mut failures,
        "consumer_failures_posts",
        &format!(
            "{thrower} wp_set_current_user({sub}); add_filter('user_has_cap', 'guide_throw'); \
             try {{ wp_count_posts('post', 'readable'); return false; }} \
             catch (Guide_Thrown $e) {{ $same = $e === $GLOBALS['guide_thrown']; }} \
             remove_filter('user_has_cap', 'guide_throw'); \
             return $same && true === is_user_logged_in() && {sub} === get_current_user_id();"
        ),
    );
    support::yes(
        php,
        &setup,
        &mut failures,
        "consumer_failures_query",
        &format!(
            "{thrower} wp_set_current_user({sub}); add_filter('user_has_cap', 'guide_throw'); \
             try {{ new WP_Query(array('post_type' => 'post')); return false; }} \
             catch (Guide_Thrown $e) {{ $named = 'from user_has_cap' === $e->getMessage(); }} \
             remove_filter('user_has_cap', 'guide_throw'); \
             return $named && true === is_user_logged_in() && {sub} === get_current_user_id();"
        ),
    );
    start(&format!(
        "{thrower} add_filter('user_has_cap', 'guide_throw'); return true;"
    ))
    .unwrap();
    let proxy = IdentityProxy::new(
        container,
        Rc::new(Recording {
            calls: Cell::new(0),
            answer: true,
        }),
    );
    let denied = !proxy.can(Some(admin_id as u64), "manage_options", &[]);
    let after = php.eval(
        "speedyspec://users/after",
        &format!(
            "remove_filter('user_has_cap', 'guide_throw'); wp_set_current_user({admin}); \
             return true === is_user_logged_in() && current_user_can('manage_options');"
        ),
    );
    support::check(
        &mut failures,
        "consumer_failures_identity",
        denied && matches!(after, Ok(speedyspec_php_ext::Value::Bool(true))),
        (denied, after),
    );

    // Another php crate's live marker can't be resolved here: the check denies, failing closed.
    start(&format!("wp_set_current_user({admin}); return true;")).unwrap();
    let marker = PhpValue::Custom {
        class: "WP_Post".into(),
        data: b"\0SpeedySpec\\WpQuery\\Live:0".to_vec(),
    };
    let query = container
        .make_port::<dyn QueryUsers>(QUERY_USERS)
        .expect("bound");
    let as_capability = query.current_user_can(&marker, &[]);
    let as_argument = query.current_user_can(&PhpValue::Str(b"edit_posts".to_vec()), &[marker]);
    support::check(
        &mut failures,
        "foreign_marker_denies",
        matches!(as_capability, Ok(false)) && matches!(as_argument, Ok(false)),
        (&as_capability, &as_argument),
    );
    support::finish(failures);
}
