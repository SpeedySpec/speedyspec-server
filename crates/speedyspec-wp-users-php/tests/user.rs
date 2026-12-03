//! The native `WP_User` and the user read functions in a worker over the prepared release, with
//! `compat/users-read`'s fixture loaded: a plugin's subclass keeps `WP_User`'s private state and its overrides run,
//! the magic properties behave as WordPress's, the class has WordPress's shape, the pluggables are ports, the area
//! wires the last-changed actions, and `map_meta_cap()` reads users through the bound ports. PHP boots once per
//! process (`harness = false`); each case is a request.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); without it the test reports that it was skipped.

mod support;

/// The fixture's id of a user label, as PHP code.
fn id(label: &str) -> String {
    format!("$GLOBALS['speedyspec_compat_users_ids']['user:{label}']")
}

fn main() {
    let Some(url) = support::mysql("users_user") else {
        return;
    };
    let booted = support::boot(&url);
    let php = &booted.php;
    let root = support::prepared();
    let setup = support::area_fixture_code("users-read", &root, false);
    let multisite = support::area_fixture_code("users-read", &root, true);
    let mut failures = 0;
    let (ed, au) = (id("ed"), id("au"));

    support::yes(
        php,
        &setup,
        &mut failures,
        "subclass_keeps_private_state",
        &format!(
            "class Guide_User extends WP_User {{ public $seen = array(); \
                 public function init($data, $site_id = 0) {{ $this->seen[] = 'init'; parent::init($data, $site_id); }} \
                 public function for_site($site_id = 0) {{ $this->seen[] = 'for_site'; parent::for_site($site_id); }} \
                 public function get_role_caps() {{ $this->seen[] = 'get_role_caps'; return parent::get_role_caps(); }} \
                 public function update_user_level_from_caps() {{ $this->seen[] = 'level'; parent::update_user_level_from_caps(); }} \
                 public function level_reduction($max, $item) {{ $this->seen[] = 'reduce'; return parent::level_reduction($max, $item); }} \
                 public function translate_level_to_cap($level) {{ $this->seen[] = 'translate'; return parent::translate_level_to_cap($level); }} \
                 public function __get($key) {{ return 'guide' === $key ? 'got' : parent::__get($key); }} \
                 public function __isset($key) {{ return 'guide' === $key || parent::__isset($key); }} \
                 public static function get_data_by($field, $value) {{ $GLOBALS['guide_static'] = true; return parent::get_data_by($field, $value); }} }} \
             $u = new Guide_User({ed}, '', 1); \
             $built = array('init', 'for_site', 'get_role_caps') === $u->seen; \
             $u->seen = array(); $u->add_cap('guide_cap'); \
             $levels = in_array('level', $u->seen, true) && in_array('reduce', $u->seen, true); \
             $u->seen = array(); $u->has_cap(7); \
             $read = Closure::bind(static fn (WP_User $x) => array($x->site_id, WP_User::$back_compat_keys), null, WP_User::class); \
             [$site, $keys] = $read($u); \
             return $built && $levels && array('translate') === $u->seen \
                 && 1 === $u->get_site_id() && 1 === $site && 'wp_user_level' === $keys['user_level'] \
                 && 'got' === $u->guide && isset($u->guide) && 'got' === $u->get('guide') && $u->has_prop('guide') \
                 && 'ed' === $u->user_login && !empty($u->allcaps['edit_others_posts']) && !empty($u->allcaps['guide_cap']) \
                 && empty($GLOBALS['guide_static']) && {ed} === $u->ID;"
        ),
    );
    support::yes(
        php,
        &setup,
        &mut failures,
        "magic_properties_match_wordpress",
        &format!(
            "$seen = array(); \
             add_action('deprecated_argument_run', function ($function, $message, $version) use (&$seen) {{ $seen[] = array($function, $message, $version); }}, 10, 3); \
             $u = new WP_User({ed}); $u->user_level = 5; \
             $set = 5 === $u->to_array()['user_level'] && !array_key_exists('user_level', get_object_vars($u)); \
             $u->update_user_level_from_caps(); $level = 7 === $u->to_array()['user_level']; \
             $f = new WP_User({ed}); $f->filter = 'display'; \
             add_filter('user_first_name', function ($v) {{ return $v . '+'; }}); \
             $named = $f->user_firstname . '|' . $f->first_name . '|' . (new WP_User({ed}))->get('first_name'); \
             $before = (new WP_User({ed}))->user_firstname; \
             unset($u->user_firstname); \
             $after = (new WP_User({ed}))->user_firstname; \
             $id = $u->id; $isset = isset($u->id); $u->id = {ed}; unset($u->id); \
             $note = array('WP_User->id', '2.1.0', 'Use <code>WP_User->ID</code> instead.'); \
             return $set && $level && 'Ed' === $before && '' === $after && 'Ed+|Ed+|Ed' === $named \
                 && {ed} === $id && $isset && array($note, $note, $note, $note) === array_map(fn ($e) => array($e[0], $e[2], $e[1]), $seen);"
        ),
    );
    support::yes(
        php,
        &multisite,
        &mut failures,
        "back_compat_keys_survive_switch_to_blog",
        &format!(
            "switch_to_blog(2); $u = new WP_User({ed}); \
             $keys = Closure::bind(static fn () => WP_User::$back_compat_keys, null, WP_User::class)(); \
             $cap_key = $u->cap_key; restore_current_blog(); \
             return 'wp_user_level' === $keys['user_level'] && 'wp_2_capabilities' === $cap_key;"
        ),
    );
    support::yes(
        php,
        &setup,
        &mut failures,
        "classes_match_wordpress",
        "$r = new ReflectionClass('WP_User'); \
         $names = array_map(fn ($p) => $p->getName(), $r->getProperties()); \
         $d = $r->getDefaultProperties(); \
         return array('data', 'ID', 'caps', 'cap_key', 'roles', 'allcaps', 'filter', 'site_id', 'back_compat_keys') === $names \
             && $r->getProperty('site_id')->isPrivate() && !$r->getProperty('site_id')->isStatic() \
             && $r->getProperty('back_compat_keys')->isPrivate() && $r->getProperty('back_compat_keys')->isStatic() \
             && 0 === $d['ID'] && array() === $d['caps'] && null === $d['cap_key'] && array() === $d['roles'] \
             && array() === $d['allcaps'] && null === $d['filter'] && 0 === $d['site_id'] && null === $d['data'] \
             && !$r->isFinal() && 1 === count($r->getAttributes('AllowDynamicProperties')) \
             && $r->getMethod('get_caps_data')->isPrivate() && $r->getMethod('_init_caps')->isProtected() \
             && $r->getMethod('get_data_by')->isStatic() && 28 === count($r->getMethods()) \
             && array('id', 'name', 'site_id') === array_map(fn ($p) => $p->getName(), $r->getMethod('__construct')->getParameters());",
    );
    support::yes(
        php,
        &setup,
        &mut failures,
        "pluggables_are_ports",
        "$file = fn ($f) => (new ReflectionFunction($f))->getFileName(); \
         return function_exists('wp_get_current_user') \
             && !str_ends_with($file('get_userdata'), 'pluggable.php') \
             && !str_ends_with($file('get_user_by'), 'pluggable.php') \
             && !str_ends_with($file('cache_users'), 'pluggable.php') \
             && !str_ends_with($file('wp_get_current_user'), 'pluggable.php');",
    );
    // ms-functions.php's user functions exist only where WordPress loads that file: on multisite (wp-settings.php
    // L505), where each is a one-line body over its native.
    support::yes(
        php,
        &setup,
        &mut failures,
        "ms_user_functions_absent_on_single_site",
        "return !function_exists('add_user_to_blog') && !function_exists('remove_user_from_blog') \
             && !function_exists('is_user_spammy');",
    );
    support::yes(
        php,
        &multisite,
        &mut failures,
        "ms_user_functions_native_on_multisite",
        "foreach (array('add_user_to_blog', 'remove_user_from_blog', 'is_user_spammy') as $f) { \
             if (!function_exists($f)) { return false; } \
             $r = new ReflectionFunction($f); \
             if (!str_ends_with($r->getFileName(), 'ms-functions.php') || 2 !== $r->getEndLine() - $r->getStartLine()) { return false; } } \
         return true;",
    );
    support::yes(
        php,
        "",
        &mut failures,
        "area_wires_last_changed",
        "foreach (array('added_user_meta', 'updated_user_meta', 'deleted_user_meta', 'add_user_role', 'set_user_role', \
             'remove_user_role') as $hook) { if (10 !== has_action($hook, 'wp_cache_set_users_last_changed')) { return false; } } \
         return true;",
    );
    support::yes(
        php,
        &multisite,
        &mut failures,
        "user_lookup_is_native",
        &format!(
            "final class Guide_By_Id implements SpeedySpec\\WpUsers\\UserById {{ public static $seen = array(); \
                 public function get_userdata($user_id) {{ self::$seen[] = $user_id; return get_user_by('id', $user_id); }} }} \
             SpeedySpec\\Container\\Container::getInstance()->bind('SpeedySpec\\WpUsers\\UserById', fn () => new Guide_By_Id(), true); \
             $caps = map_meta_cap('edit_user', {ed}, {au}); \
             return in_array({ed}, Guide_By_Id::$seen, true) && array('do_not_allow') === $caps;"
        ),
    );
    support::finish(failures);
}
