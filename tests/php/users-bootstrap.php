<?php

declare(strict_types=1);

/**
 * Loads what WordPress's roles, capability and user read tests need around the native `WP_Roles`, `WP_Role`,
 *  `map_meta_cap()`, `WP_User` and user read functions: the taxonomy tests' bootstrap (the stub test case, WordPress's
 *  own files over the native post, meta, options and taxonomy functions, the seeded tables, WordPress's default roles
 *  from `populate_roles()`, and the built-in taxonomies), then what WordPress's install and test bootstrap give the
 *  tests (wp-admin's user functions, the mock mailer, the site's options and its `admin` user).
 *
 *  WordPress's user writes, queries and current-user functions (`wp_insert_user()`, `WP_User_Query`,
 *  `wp_get_current_user()`) stay WordPress's own in the prepared release until the users port's phases 3 to 5; they
 *  reach the natives.
 *
 *  `SPEEDYSPEC_USERS_WP_ROOT` is the prepared release. `WP_TESTS_MULTISITE=1` makes the install a multisite one, as
 *  WordPress's own bootstrap does.
 */

if (!class_exists('WP_Roles', false) || !function_exists('map_meta_cap'))
{
    throw new RuntimeException('The native roles are not loaded: run these tests in the embedded PHP.');
}

$speedyspec_root = getenv('SPEEDYSPEC_USERS_WP_ROOT');
if (!$speedyspec_root)
{
    throw new RuntimeException('Set SPEEDYSPEC_USERS_WP_ROOT to the prepared WordPress release.');
}
putenv('SPEEDYSPEC_TAXONOMY_WP_ROOT=' . $speedyspec_root);
// New sites get their tables and roles, as wp_initialize_site() makes them (includes/factory.php).
define('SPEEDYSPEC_FACTORY_SITE_TABLES', true);
// WordPress's test configuration (wp-tests-config-sample.php, tests/phpunit/includes/bootstrap.php): WP_DEBUG on, so
// wp_trigger_error() raises its warnings, and the test data's languages directory.
define('WP_DEBUG', true);
define('WP_LANG_DIR', __DIR__ . '/data/languages');
define('WP_TESTS_DOMAIN', 'example.org');
// tests/phpunit/includes/bootstrap.php's $_SERVER['HTTP_HOST'], and the site URL wp_guess_url() answers: WordPress's test
// case resets $_SERVER before each test (tests_reset__SERVER()), so it answers the install's URL throughout; this
// harness's test case doesn't, so the URL is pinned to the one the install used.
$_SERVER['HTTP_HOST'] = WP_TESTS_DOMAIN;
if (!defined('WP_SITEURL')) {
    define('WP_SITEURL', 'http://' . WP_TESTS_DOMAIN);
}
define('WP_TESTS_EMAIL', 'admin@example.org');
define('WP_TESTS_TITLE', 'Test Blog');
// Users are made through wp_insert_user(), as WordPress's factory makes them: user.php's tests read the meta it writes.
define('SPEEDYSPEC_FACTORY_USERS_INSERT', true);
// WordPress's test helpers WP_UnitTestCase::go_to() calls (_cleanup_query_vars()), which multisite.php's author
// archive test reaches.
require_once __DIR__ . '/includes/functions.php';
require __DIR__ . '/taxonomy-bootstrap.php';

// wp-admin's user functions: the prepared file's wp_delete_user() and get_editable_roles() are one line over the native
// area's natives; the rest are WordPress's own.
require_once ABSPATH . 'wp-admin/includes/user.php';

// wp_initial_constants() (default-constants.php L75): the blog id is 1 on a single site.
$GLOBALS['blog_id'] = $GLOBALS['blog_id'] ?? 1;

// The install's options the tests read (populate_options()): the link manager is off.
update_option('link_manager_enabled', '0');

// The classes the tests make: comments (the factory's comments) and the block editor context (edit_block_binding).
require_once ABSPATH . WPINC . '/class-wp-comment.php';
require_once ABSPATH . WPINC . '/class-wp-block-editor-context.php';

// The users table as the install makes it: multisite's has `spam` and `deleted` (schema.php's global tables on
// multisite), a single site's doesn't. The runs share the database, so each makes the table its own shape.
$speedyspec_columns = $GLOBALS['wpdb']->get_col("SHOW COLUMNS FROM {$GLOBALS['wpdb']->users}");
if (is_multisite() && !in_array('spam', $speedyspec_columns, true))
{
    $GLOBALS['wpdb']->query("ALTER TABLE {$GLOBALS['wpdb']->users} ADD spam tinyint(2) NOT NULL default '0', ADD deleted tinyint(2) NOT NULL default '0'");
}
elseif (!is_multisite() && in_array('spam', $speedyspec_columns, true))
{
    $GLOBALS['wpdb']->query("ALTER TABLE {$GLOBALS['wpdb']->users} DROP COLUMN spam, DROP COLUMN deleted");
}
unset($speedyspec_columns);

// On multisite, the network tables (the super admins are the site_admins network option), as the install makes them.
if (is_multisite())
{
    require_once ABSPATH . 'wp-admin/includes/schema.php';
    foreach (preg_split('/;\s*\n/', wp_get_db_schema('ms_global')) as $speedyspec_statement)
    {
        $speedyspec_statement = trim($speedyspec_statement);
        if ('' !== $speedyspec_statement)
        {
            $GLOBALS['wpdb']->query(preg_replace('/^CREATE TABLE /', 'CREATE TABLE IF NOT EXISTS ', $speedyspec_statement));
        }
    }
    if (!$GLOBALS['wpdb']->get_var("SELECT id FROM {$GLOBALS['wpdb']->site} WHERE id = 1"))
    {
        $GLOBALS['wpdb']->insert($GLOBALS['wpdb']->site, array('id' => 1, 'domain' => 'example.org', 'path' => '/'));
    }
    update_site_option('siteurl', get_option('siteurl'));
    // The install's super admins (populate_network(): the `admin` user alone). The database outlives a run, and a
    // test class's grant_super_admin() of a factory login ("User 6") would otherwise make a later run's user of that
    // login a super admin.
    update_site_option('site_admins', array('admin'));
    // add_user_to_blog() and the rest of ms-functions.php, and ms-default-filters.php's switch of the roles and the
    // current user's capabilities when the blog switches, WordPress's own.
    require_once ABSPATH . WPINC . '/ms-functions.php';
    add_action('switch_blog', 'wp_switch_roles_and_user', 1, 2);
    // ms-default-filters.php L33: logins are lower case on multisite.
    add_filter('sanitize_user', 'strtolower');
    // get_sites()' query class and wp-admin's wpmu_delete_user(), WordPress's own.
    require_once ABSPATH . WPINC . '/class-wp-site-query.php';
    // WP::parse_request()'s rewrite matching, which go_to() runs (wp-settings.php loads it).
    require_once ABSPATH . WPINC . '/class-wp-matchesmapregex.php';
    require_once ABSPATH . 'wp-admin/includes/ms.php';
}

// The plugin directory constants, as wp-settings.php defines them, then wp-settings.php's `muplugins_loaded` (L582),
// where the native users area defines the cookie constants (ms_cookie_constants() on multisite, then
// wp_cookie_constants()) that the sign-in and cookie functions read.
require_once ABSPATH . WPINC . '/default-constants.php';
wp_plugin_directory_constants();
do_action('muplugins_loaded');

// WordPress's test case resets $_SERVER before each test (set_up() calls tests_reset__SERVER(), in
// tests/phpunit/includes/functions.php): the request method and address a test changed go back to 'GET' and
// '127.0.0.1', so a session a test creates records the same `ip`. RC2's reset never touches HTTP_USER_AGENT, which a
// command-line run has none of; the harness removes it before each test so a value the embedded runtime or an earlier
// test left can't add a `ua` to a session (not RC2's: a guard to RC2's starting state). Kept to this suite through a
// PHPUnit event subscriber, so the shared WP_UnitTestCase is untouched.
final class SpeedySpec_Users_Reset_Server implements PHPUnit\Event\Test\PreparationStartedSubscriber
{
    public function notify(PHPUnit\Event\Test\PreparationStarted $event): void
    {
        $_SERVER['REQUEST_METHOD'] = 'GET';
        $_SERVER['REMOTE_ADDR'] = '127.0.0.1';
        unset($_SERVER['HTTP_USER_AGENT']);
    }
}
PHPUnit\Event\Facade::instance()->registerSubscriber(new SpeedySpec_Users_Reset_Server());

// WordPress's test bootstrap overrides PHPMailer (tests/phpunit/includes/bootstrap.php L372-L375): user.php's tests
// reset it in set_up() and read the mails wp_new_user_notification() and the email-change confirmations send.
require_once __DIR__ . '/includes/mock-mailer.php';
$GLOBALS['phpmailer'] = new MockPHPMailer(true);

/**
 * Defines only the named functions from a release file (as compat/theme-json/setup.php's compat_load_functions()), so
 *  a file whose other functions the setup stubs or the areas declare can still lend the ones user.php's tests reach.
 */
function speedyspec_users_load_functions(string $file, array $names): void
{
    $tokens = token_get_all(file_get_contents(ABSPATH . $file));
    $count = count($tokens);
    for ($i = 0; $i < $count; $i++)
    {
        if (!is_array($tokens[$i]) || T_FUNCTION !== $tokens[$i][0])
        {
            continue;
        }
        $j = $i + 1;
        while ($j < $count && is_array($tokens[$j]) && T_WHITESPACE === $tokens[$j][0])
        {
            $j++;
        }
        if (!is_array($tokens[$j]) || T_STRING !== $tokens[$j][0] || !in_array($tokens[$j][1], $names, true)
            || function_exists($tokens[$j][1]))
        {
            continue;
        }
        $source = '';
        $depth = 0;
        $opened = false;
        for ($k = $i; $k < $count; $k++)
        {
            $text = is_array($tokens[$k]) ? $tokens[$k][1] : $tokens[$k];
            $source .= $text;
            $opens = '{' === $text
                || (is_array($tokens[$k]) && in_array($tokens[$k][0], [T_CURLY_OPEN, T_DOLLAR_OPEN_CURLY_BRACES], true));
            if ($opens)
            {
                $depth++;
                $opened = true;
            }
            elseif ('}' === $text)
            {
                $depth--;
                if ($opened && 0 === $depth)
                {
                    break;
                }
            }
        }
        eval($source);
    }
}

// What wp-settings.php loads and user.php's tests reach: class-wp-user-query.php (the prepared release's stub, since
// the native area declares WP_User_Query; it declares WP_Session_Tokens and WP_User_Meta_Session_Tokens too),
// l10n.php's locale switching (with no switcher, as l10n.php's own functions answer without one), wp_parse_url(),
// and wp-admin's new admin email confirmation.
require_once ABSPATH . WPINC . '/class-wp-user-query.php';
speedyspec_users_load_functions('wp-includes/l10n.php', ['switch_to_locale', 'switch_to_user_locale',
    'restore_previous_locale', 'restore_current_locale', 'is_locale_switched', 'get_available_languages',
    'get_user_locale', 'get_locale', 'determine_locale']);
speedyspec_users_load_functions('wp-includes/http.php', ['wp_parse_url', '_wp_translate_php_url_constant_to_key',
    '_get_component_from_parsed_url_array']);
require_once ABSPATH . 'wp-admin/includes/misc.php';
// deprecated.php's is_blog_user() and author-template.php's get_author_posts_url(), which multisite.php's tests call.
speedyspec_users_load_functions('wp-includes/deprecated.php', ['is_blog_user']);
speedyspec_users_load_functions('wp-includes/author-template.php', ['get_author_posts_url']);

// wp-settings.php has fired plugins_loaded before any test runs: WP_User_Query::query() expects it.
$GLOBALS['wp_actions']['plugins_loaded'] = 1;

// The install WordPress's tests run on (tests/phpunit/includes/install.php, wp_install()): the site's URLs, title and
// admin email from the test configuration, and user 1 is `admin` with that email (wp_install()'s
// wp_create_user( 'admin', …, WP_TESTS_EMAIL ) and wp_install()'s $user->user_url = wp_guess_url() (upgrade.php
// L95-L133)); the fixture's user 1 keeps its id and role.
update_option('home', 'http://' . WP_TESTS_DOMAIN);
update_option('siteurl', 'http://' . WP_TESTS_DOMAIN);
update_option('blogname', WP_TESTS_TITLE);
update_option('admin_email', WP_TESTS_EMAIL);
$GLOBALS['wpdb']->update($GLOBALS['wpdb']->users, array('user_login' => 'admin', 'user_nicename' => 'admin',
    'user_email' => WP_TESTS_EMAIL, 'display_name' => 'admin', 'user_url' => wp_guess_url()), array('ID' => 1));
clean_user_cache(1);

// wp-settings.php's translation machinery (L122-L127, L174-L177, L496-L497 and L751-L763), which the locale switch of
// wp_new_user_notification() reaches, WordPress's own; l10n.php's translation functions stay the setup's stand-ins.
foreach (array('pomo/mo.php', 'l10n/class-wp-translation-controller.php', 'l10n/class-wp-translations.php',
    'l10n/class-wp-translation-file.php', 'l10n/class-wp-translation-file-mo.php',
    'l10n/class-wp-translation-file-php.php', 'class-wp-textdomain-registry.php', 'class-wp-locale.php',
    'class-wp-locale-switcher.php') as $speedyspec_file)
{
    require_once ABSPATH . WPINC . '/' . $speedyspec_file;
}
speedyspec_users_load_functions('wp-includes/l10n.php', ['load_default_textdomain', 'load_textdomain',
    'unload_textdomain', 'is_textdomain_loaded', 'get_translations_for_domain', 'translate', 'translate_with_gettext_context',
    'load_script_textdomain', 'wp_get_l10n_php_file_data']);
$GLOBALS['wp_textdomain_registry'] = new WP_Textdomain_Registry();
$GLOBALS['wp_textdomain_registry']->init();
$GLOBALS['wp_locale'] = new WP_Locale();
$GLOBALS['wp_locale_switcher'] = new WP_Locale_Switcher();
$GLOBALS['wp_locale_switcher']->init();

// wp-admin/includes/admin-filters.php L128: the profile update sends the email change confirmation.
add_action('personal_options_update', 'send_confirmation_on_profile_email');

// What auth.php's tests reach that stays WordPress's own until the users port's phase 8 (password resets and
// application passwords): default-filters.php L345-L346's application password status and its application password
// `authenticate` and `determine_current_user` callbacks (the native area wires the username, email, spam and cookie
// callbacks itself at request start), rest-api.php's application password status functions, the user request and
// application password classes wp-settings.php loads, WordPress's test bootstrap's fake hasher (bootstrap.php L401),
// and theme.php's is_customize_preview(), which wp-admin/includes/upgrade.php (pluggable/signatures.php's data
// provider) reaches.
speedyspec_users_load_functions('wp-includes/rest-api.php', ['rest_application_password_collect_status',
    'rest_get_authenticated_app_password']);
add_action('application_password_failed_authentication', 'rest_application_password_collect_status');
add_action('application_password_did_authenticate', 'rest_application_password_collect_status', 10, 2);
add_filter('authenticate', 'wp_authenticate_application_password', 20, 3);
add_filter('determine_current_user', 'wp_validate_application_password', 20);
require_once ABSPATH . WPINC . '/class-wp-user-request.php';
require_once ABSPATH . WPINC . '/class-wp-application-passwords.php';
require_once __DIR__ . '/includes/class-wp-fake-hasher.php';
speedyspec_users_load_functions('wp-includes/theme.php', ['is_customize_preview']);
// On multisite, ms-load.php's is_subdomain_install(): admin.php's ms-admin-filters.php (L27) hooks
// avoid_blog_page_permalink_collision() to wp_insert_post_data, and it asks.
if (is_multisite())
{
    speedyspec_users_load_functions('wp-includes/ms-load.php', ['is_subdomain_install']);
}
