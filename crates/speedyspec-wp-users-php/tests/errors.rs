//! An exception thrown in a role or capability hook reaches the caller unchanged, and leaves what WordPress leaves.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

fn main() {
    let Some(url) = support::mysql("users_errors") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let setup = support::fixture_code(&support::prepared(), false);
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);
    let throws = |hook: &str, accepted: u8, call: &str| {
        format!(
            "class Guide_Thrown extends RuntimeException {{}} \
             function guide_throw(...$a) {{ throw new Guide_Thrown('from {hook}'); }} \
             add_filter('{hook}', 'guide_throw', 10, {accepted}); \
             try {{ {call}; return false; }} catch (Guide_Thrown $e) {{ return 'from {hook}' === $e->getMessage(); }}"
        )
    };
    yes(
        "map_meta_cap_throws",
        &throws("map_meta_cap", 4, "map_meta_cap('edit_posts', 1)"),
    );
    yes(
        "auth_meta_throws",
        &throws(
            "auth_post_meta_public_key",
            6,
            "map_meta_cap('edit_post_meta', 1, $GLOBALS['speedyspec_compat_caps_ids']['post:publish'], 'public_key')",
        ),
    );
    yes(
        "role_has_cap_throws",
        &throws("role_has_cap", 3, "get_role('author')->has_cap('read')"),
    );
    yes(
        "wp_roles_init_throws_after_the_objects",
        &format!(
            "{} ",
            throws("wp_roles_init", 1, "$GLOBALS['wp_roles']->init_roles()")
                .replace("return 'from wp_roles_init' === $e->getMessage();", "return 'from wp_roles_init' === $e->getMessage() && get_role('author') instanceof WP_Role;")
        ),
    );
    support::finish(failures);
}
