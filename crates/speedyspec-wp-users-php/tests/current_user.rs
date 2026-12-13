//! The native current user in a worker over the prepared release, with `compat/users-current`'s fixture loaded:
//! `wp_set_current_user()`'s early exit and answer, `_wp_get_current_user()`'s branches, the three pluggables as
//! ports declared before pluggable.php loads, RC2's signatures for all eight functions, no default callbacks, and
//! `map_meta_cap()`'s current user read through the bound `CurrentUserGetter`. PHP boots once per process
//! (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

/// The fixture's id of a user label, as PHP code.
fn id(label: &str) -> String {
    format!("$GLOBALS['speedyspec_compat_users_ids']['user:{label}']")
}

fn main() {
    let Some(url) = support::mysql("users_current") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let root = support::prepared();
    let setup = support::area_fixture_code("users-current", &root, false);
    let multisite = support::area_fixture_code("users-current", &root, true);
    let mut failures = 0;
    let (admin, ed, sub, by_login) = (id("admin"), id("ed"), id("sub"), id("foo"));

    // Review Focus 1: the early exit is `instanceof WP_User`, `(int) $id === ->ID` as held, and `null !== $id`; the
    // answer is the global after `set_current_user`, so a listener that replaces it changes the answer.
    support::yes(
        php,
        &setup,
        &mut failures,
        "set_current_user_matches_wordpress",
        &format!(
            "$GLOBALS['guide_fired'] = 0; $GLOBALS['guide_replace'] = null; \
             function guide_on_set() {{ $GLOBALS['guide_fired']++; \
                 if (null !== $GLOBALS['guide_replace']) {{ $GLOBALS['current_user'] = new WP_User($GLOBALS['guide_replace']); }} }} \
             add_action('set_current_user', 'guide_on_set'); \
             $u = wp_set_current_user({admin}); \
             $first = 1 === $GLOBALS['guide_fired'] && $u === $GLOBALS['current_user'] && {admin} === $u->ID \
                 && {admin} === $GLOBALS['user_ID'] && 'admin' === $GLOBALS['user_login'] && 10 === $GLOBALS['user_level']; \
             $s = wp_set_current_user(strval({admin})); \
             $kept = 1 === $GLOBALS['guide_fired'] && $s === $u; \
             $n = wp_set_current_user(null, 'foo'); \
             $by_name = 2 === $GLOBALS['guide_fired'] && {by_login} === $n->ID; \
             $f = wp_set_current_user('ed'); \
             $non_numeric = 3 === $GLOBALS['guide_fired'] && {ed} === $f->ID; \
             $GLOBALS['guide_replace'] = {admin}; \
             $r = wp_set_current_user({sub}); $GLOBALS['guide_replace'] = null; \
             $replaced = 4 === $GLOBALS['guide_fired'] && {admin} === $r->ID && $r === $GLOBALS['current_user'] \
                 && {sub} === $GLOBALS['user_ID']; \
             $GLOBALS['current_user']->ID = (string) {admin}; \
             $again = wp_set_current_user({admin}); \
             $strict = 5 === $GLOBALS['guide_fired'] && {admin} === $again->ID; \
             $GLOBALS['current_user'] = (object) array('ID' => {admin}); \
             $std = wp_set_current_user({admin}); \
             $not_wp_user = 6 === $GLOBALS['guide_fired'] && $std instanceof WP_User; \
             $GLOBALS['guide_replace'] = 0; \
             add_action('set_current_user', 'guide_null', 11); \
             function guide_null() {{ $GLOBALS['current_user'] = null; }} \
             $nulled = null === wp_set_current_user({ed}); \
             return $first && $kept && $by_name && $non_numeric && $replaced && $strict && $not_wp_user && $nulled;"
        ),
    );

    // A set_current_user listener that unsets the global: RC2's wp_set_current_user() and _wp_get_current_user()
    // return their local $current_user, which still holds the new user, so is_user_logged_in() answers rather than
    // calling exists() on null.
    support::yes(
        php,
        &setup,
        &mut failures,
        "unset_current_user_keeps_the_answer",
        &format!(
            "function guide_unset_current_user() {{ unset($GLOBALS['current_user']); }} \
             function guide_determine_admin() {{ return {admin}; }} \
             add_action('set_current_user', 'guide_unset_current_user'); \
             add_filter('determine_current_user', 'guide_determine_admin'); \
             $u = wp_set_current_user({admin}); \
             $set = $u instanceof WP_User && {admin} === $u->ID && !array_key_exists('current_user', $GLOBALS); \
             $logged_in = is_user_logged_in(); \
             $got = wp_get_current_user(); \
             $get = $got instanceof WP_User && {admin} === $got->ID; \
             return $set && true === $logged_in && $get && {admin} === get_current_user_id();"
        ),
    );

    // Review Focus 2, but XML-RPC (the compat replay's last scenario).
    support::yes(
        php,
        &setup,
        &mut failures,
        "current_user_shapes",
        &format!(
            "$GLOBALS['guide_determined'] = array(); $GLOBALS['guide_answer'] = {ed}; \
             function guide_determine($id) {{ $GLOBALS['guide_determined'][] = $id; return $GLOBALS['guide_answer']; }} \
             add_filter('determine_current_user', 'guide_determine'); \
             $ok = true; \
             foreach (array('unset', null, 0, '0', '', array()) as $shape) {{ \
                 if ('unset' === $shape) {{ unset($GLOBALS['current_user']); }} else {{ $GLOBALS['current_user'] = $shape; }} \
                 $ok = $ok && {ed} === wp_get_current_user()->ID; }} \
             $ok = $ok && 6 === count($GLOBALS['guide_determined']) && array(false) === array_unique($GLOBALS['guide_determined']); \
             foreach (array(5, 'abc', (object) array('name' => 'x')) as $junk) {{ \
                 $GLOBALS['current_user'] = $junk; $ok = $ok && 0 === wp_get_current_user()->ID; }} \
             $GLOBALS['current_user'] = (object) array('ID' => {admin}); \
             $upgraded = wp_get_current_user(); \
             $ok = $ok && $upgraded instanceof WP_User && {admin} === $upgraded->ID && $upgraded === $GLOBALS['current_user']; \
             class Guide_Current extends WP_User {{}} \
             $g = new Guide_Current({sub}); $GLOBALS['current_user'] = $g; \
             $ok = $ok && $g === wp_get_current_user() && 6 === count($GLOBALS['guide_determined']); \
             foreach (array(array((string) {admin}, {admin}), array({admin}, {admin}), array(true, 0), array(0, 0), array(false, 0), array('foo', {by_login})) as [$answer, $want]) {{ \
                 $GLOBALS['guide_answer'] = $answer; $GLOBALS['current_user'] = null; \
                 $ok = $ok && $want === wp_get_current_user()->ID; }} \
             return $ok && 12 === count($GLOBALS['guide_determined']);"
        ),
    );

    // The pluggables are declared by the area before pluggable.php loads (its guarded copies are skipped), and all
    // eight functions have RC2's parameters and defaults.
    support::yes(
        php,
        &setup,
        &mut failures,
        "pluggables_are_ports",
        "$sig = function ($f) { $r = new ReflectionFunction($f); \
             return array(str_ends_with((string) $r->getFileName(), 'pluggable.php'), array_map(fn ($p) => array($p->getName(), \
                 $p->isDefaultValueAvailable() ? $p->getDefaultValue() : ($p->isVariadic() ? '...' : 'required')), $r->getParameters())); }; \
         $want = array( \
             'wp_set_current_user' => array(array('id', 'required'), array('name', '')), \
             'wp_get_current_user' => array(), \
             'is_user_logged_in' => array(), \
             '_wp_get_current_user' => array(), \
             'get_current_user_id' => array(), \
             'setup_userdata' => array(array('for_user_id', 0)), \
             'current_user_can' => array(array('capability', 'required'), array('args', '...')), \
             'current_user_can_for_site' => array(array('site_id', 'required'), array('capability', 'required'), array('args', '...')), \
         ); \
         foreach ($want as $f => $params) { if (array(false, $params) !== $sig($f)) { return $f; } } \
         return function_exists('wp_set_current_user') && str_contains(file_get_contents(ABSPATH . WPINC . '/pluggable.php'), \"if ( ! function_exists( 'wp_set_current_user' ) ) :\");",
    );

    // A worker runs neither default-filters.php nor wp-settings.php: the area adds WordPress's own callbacks on
    // determine_current_user (phase 7: the auth and logged_in cookies, at 10 and 20), and nothing on
    // set_current_user (kses and the block supports own theirs).
    support::yes(
        php,
        "",
        &mut failures,
        "no_default_callbacks",
        "return 10 === has_filter('determine_current_user', 'wp_validate_auth_cookie') \
             && 20 === has_filter('determine_current_user', 'wp_validate_logged_in_cookie') \
             && false === has_action('set_current_user');",
    );

    // `is_super_admin()` with no argument reaches the current user through the CurrentUserGetter bound at its key.
    support::yes(
        php,
        &multisite,
        &mut failures,
        "user_lookup_reads_current_user",
        &format!(
            "final class Guide_Getter implements SpeedySpec\\WpUsers\\CurrentUserGetter {{ public static $calls = 0; \
                 public function wp_get_current_user() {{ self::$calls++; return new WP_User({admin}); }} }} \
             wp_set_current_user(0); \
             $before = is_super_admin(); \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\CurrentUserGetter', fn () => new Guide_Getter(), true); \
             return false === $before && true === is_super_admin() && Guide_Getter::$calls > 0;"
        ),
    );
    support::finish(failures);
}
