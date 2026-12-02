//! The native roles and capability mapping in a worker over the prepared release, with the compat fixture loaded:
//! plugins changing `$wp_roles` directly, subclasses whose overrides run, `map_meta_cap`'s filter at every level, the
//! classes' shape, the defaults the area wires, and WordPress's own `WP_User::has_cap()` reaching the natives. PHP
//! boots once per process (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

fn main() {
    let Some(url) = support::mysql("users_roles") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let setup = support::fixture_code(&support::prepared(), false);
    let mut failures = 0;
    let mut yes = |name: &str, code: &str| support::yes(php, &setup, &mut failures, name, code);

    yes(
        "live_mutation_matches_wordpress",
        "$GLOBALS['wp_roles']->roles['editor']['capabilities']['plugin_cap'] = true; \
         $role_lacks = !isset(get_role('editor')->capabilities['plugin_cap']); \
         $GLOBALS['wp_roles']->add_cap('author', 'another'); \
         $stored = get_option('wp_user_roles'); \
         return $role_lacks && !empty($stored['editor']['capabilities']['plugin_cap']) \
             && !empty($stored['author']['capabilities']['another']);",
    );
    yes(
        "global_roles_skip_the_option",
        "$before = get_option('wp_user_roles'); \
         $GLOBALS['wp_user_roles'] = array('custom' => array('name' => 'Custom', 'capabilities' => array('read' => true))); \
         $GLOBALS['wp_roles'] = new WP_Roles(); \
         $added = add_role('temp', 'Temp', array('read')); $GLOBALS['wp_roles']->add_cap('custom', 'edit_posts'); \
         return false === $GLOBALS['wp_roles']->use_db && $added instanceof WP_Role \
             && array('custom' => 'Custom', 'temp' => 'Temp') === $GLOBALS['wp_roles']->get_names() \
             && !empty($GLOBALS['wp_roles']->roles['custom']['capabilities']['edit_posts']) \
             && $before === get_option('wp_user_roles');",
    );
    yes(
        "super_admins_global_blocks_grants",
        "$GLOBALS['super_admins'] = array('someone'); \
         return array('someone') === get_super_admins() && false === grant_super_admin(1) && false === revoke_super_admin(1);",
    );
    yes(
        "subclass_overrides_run",
        "class Guide_Roles extends WP_Roles { public $seen = array(); \
             protected function get_roles_data() { $this->seen[] = 'data'; return array('only' => array('name' => 'Only', 'capabilities' => array())); } \
             public function init_roles() { $this->seen[] = 'init'; parent::init_roles(); } } \
         $roles = new Guide_Roles(); \
         return array('data', 'init') === $roles->seen && array('only' => 'Only') === $roles->get_names();",
    );
    yes(
        "filters_fire_per_level",
        "$GLOBALS['speedyspec_compat_caps_log'] = array(); speedyspec_compat_caps_watch(true); \
         $caps = map_meta_cap('edit_comment', $GLOBALS['speedyspec_compat_caps_ids']['user:au'], $GLOBALS['speedyspec_compat_caps_ids']['comment:on_post']); \
         speedyspec_compat_caps_watch(false); \
         $seen = array_column(array_filter($GLOBALS['speedyspec_compat_caps_log'], fn ($e) => isset($e['hook'])), 'args'); \
         add_filter('map_meta_cap', 'speedyspec_compat_caps_reenter', 10, 4); \
         $again = map_meta_cap('edit_posts', 1); \
         remove_filter('map_meta_cap', 'speedyspec_compat_caps_reenter', 10); \
         return 2 === count($seen) && 'edit_post' === $seen[0][1] && 'edit_comment' === $seen[1][1] \
             && array('edit_published_posts') === $caps \
             && array('edit_posts', 'edit_theme_options') === $again;",
    );
    yes(
        "wp_roles_keeps_a_subclass",
        "class Guide_Kept_Roles extends WP_Roles {} $GLOBALS['wp_roles'] = new Guide_Kept_Roles(); \
         return wp_roles() === $GLOBALS['wp_roles'] && wp_roles() instanceof Guide_Kept_Roles;",
    );
    yes(
        "classes_match_wordpress",
        "$r = new ReflectionClass('WP_Roles'); $o = new ReflectionClass('WP_Role'); \
         $props = array_map(fn ($p) => $p->getName(), $r->getProperties()); \
         $defaults = $r->getDefaultProperties(); \
         return array('roles', 'role_objects', 'role_names', 'role_key', 'use_db', 'site_id') === $props \
             && $r->getProperty('site_id')->isProtected() && !$r->isFinal() && !$o->isFinal() \
             && array() === $defaults['role_objects'] && true === $defaults['use_db'] && 0 === $defaults['site_id'] \
             && array('name', 'capabilities') === array_map(fn ($p) => $p->getName(), $o->getProperties()) \
             && 1 === count($r->getAttributes('AllowDynamicProperties')) && 1 === count($o->getAttributes('AllowDynamicProperties')) \
             && $r->getMethod('get_roles_data')->isProtected() && $r->getMethod('_init')->isProtected();",
    );
    yes(
        "area_wires_defaults",
        "return 1 === has_filter('user_has_cap', 'wp_maybe_grant_install_languages_cap') \
             && 1 === has_filter('user_has_cap', 'wp_maybe_grant_resume_extensions_caps') \
             && 1 === has_filter('user_has_cap', 'wp_maybe_grant_site_health_caps');",
    );
    yes(
        "current_user_can_reaches_the_native",
        "$admin = $GLOBALS['speedyspec_compat_caps_ids']['user:admin']; \
         $au = $GLOBALS['speedyspec_compat_caps_ids']['user:au']; \
         return user_can($admin, 'install_languages') && user_can($admin, 'view_site_health_checks') \
             && user_can($au, 'edit_post', $GLOBALS['speedyspec_compat_caps_ids']['post:draft']) \
             && !user_can($au, 'edit_post', $GLOBALS['speedyspec_compat_caps_ids']['post:by_editor']) \
             && user_can($admin, 'edit_post', get_post($GLOBALS['speedyspec_compat_caps_ids']['post:by_editor']));",
    );
    support::finish(failures);
}
