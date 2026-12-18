//! `WP_Post`, declared by the area (WordPress 7.2-RC2's class, each method one native call) in place of
//! `class-wp-post.php`, which the prepared release stubs:
//!
//! - `wp_post_is_declared_natively`: the class comes from the embedded `speedyspec://wp-post-class`, final, with
//!   `#[AllowDynamicProperties]` and the 24 declared properties in stock order with stock defaults.
//! - `wp_post_get_undeclared`: `page_template`, `ancestors`, `post_category` and `tags_input` answer what stock's
//!   formulas answer, and an undeclared key reads the post's meta of that key (`''` when it has none).
//! - `wp_post_isset`: the four magic keys are always set; another key is set when the post has that meta.
//! - `wp_post_dynamic_write`: a property written on the object is read back, with no deprecation.
//! - `wp_post_filter`: the same filter answers the object itself, another context sanitizes the object in place,
//!   and `raw` reads the post again.
//! - `to_array_includes_ancestors_and_terms`: the declared properties then the four magic keys.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_posts_class`).

mod support;

use support::yes;

/// A page with a parent, a template, a custom field and the post's default category.
const SEED: &str = r#"
$parent = wp_insert_post(['post_title' => 'Parent', 'post_type' => 'page', 'post_status' => 'publish']);
$id = wp_insert_post(['post_title' => 'Child', 'post_type' => 'page', 'post_status' => 'publish', 'post_parent' => $parent]);
update_post_meta($id, '_wp_page_template', 'tpl.php');
add_post_meta($id, 'custom_key', 'custom value');
$post_id = wp_insert_post(['post_title' => 'Post', 'post_status' => 'publish', 'tags_input' => ['one', 'two']]);
"#;

const PROPERTIES: &str = "['ID', 'post_author', 'post_date', 'post_date_gmt', 'post_content', 'post_title', \
    'post_excerpt', 'post_status', 'comment_status', 'ping_status', 'post_password', 'post_name', 'to_ping', \
    'pinged', 'post_modified', 'post_modified_gmt', 'post_content_filtered', 'post_parent', 'guid', 'menu_order', \
    'post_type', 'post_mime_type', 'comment_count', 'filter']";

const DEFAULTS: &str = "[null, '0', '0000-00-00 00:00:00', '0000-00-00 00:00:00', '', '', '', 'publish', 'open', \
    'open', '', '', '', '', '0000-00-00 00:00:00', '0000-00-00 00:00:00', '', 0, '', 0, 'post', '', '0', null]";

fn main() {
    let Some(url) = support::mysql("posts_class") else {
        return;
    };
    let (_release, root) = support::prepared_with("posts-class", true);
    let (php, _container) = support::boot_with(&url, false, true);
    let setup = support::write_setup_code(&root);
    let mut ok = true;
    ok &= yes(
        &php,
        &setup,
        "wp_post_is_declared_natively",
        &format!(
            r#"$c = new ReflectionClass('WP_Post');
            $names = array_map(fn ($p) => $p->getName(), $c->getProperties());
            $defaults = array_map(fn ($p) => $p->getDefaultValue(), $c->getProperties());
            return !$c->isInternal() && 'speedyspec://wp-post-class' === $c->getFileName() && $c->isFinal()
                && 1 === count($c->getAttributes('AllowDynamicProperties'))
                && {PROPERTIES} === $names && {DEFAULTS} === $defaults
                ? true : [$c->getFileName(), $names, $defaults];"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "wp_post_get_undeclared",
        &format!(
            r#"{SEED}
            $p = get_post($id);
            $q = get_post($post_id);
            $categories = wp_list_pluck(get_the_terms($q, 'category') ?: [], 'term_id');
            $tags = wp_list_pluck(get_the_terms($q, 'post_tag') ?: [], 'name');
            $got = [$p->page_template, $p->ancestors, $p->post_category, $q->post_category, $q->tags_input,
                $p->custom_key, $p->missing_key];
            $want = ['tpl.php', [$parent], [], $categories, $tags, 'custom value', ''];
            return $want === $got && [] !== $categories && 2 === count($tags) ? true : [$got, $want];"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "wp_post_isset",
        &format!(
            r#"{SEED}
            $p = get_post($id);
            $got = [isset($p->ancestors), isset($p->page_template), isset($p->post_category), isset($p->tags_input),
                isset($p->custom_key), isset($p->missing_key)];
            return [true, true, true, true, true, false] === $got ? true : $got;"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "wp_post_dynamic_write",
        r#"$deprecated = [];
            set_error_handler(function ($no, $message) use (&$deprecated) { $deprecated[] = $message; return true; }, E_DEPRECATED);
            $p = new WP_Post((object) ['ID' => 7, 'post_title' => 'T', 'extra' => 'from constructor']);
            $p->dynamic = 'written';
            restore_error_handler();
            return 7 === $p->ID && 'T' === $p->post_title && 'from constructor' === $p->extra
                && 'written' === $p->dynamic && [] === $deprecated ? true : [$p, $deprecated];"#,
    );
    ok &= yes(
        &php,
        &setup,
        "wp_post_filter",
        &format!(
            r#"{SEED}
            $p = get_post($id);
            $same = $p->filter('raw');
            $display = $p->filter('display');
            $raw = $display->filter('raw');
            return $p === $same && $p === $display && 'display' === $display->filter
                && $display === $display->filter('display') && $raw instanceof WP_Post && $raw !== $p
                && 'raw' === $raw->filter && $raw->ID === $id
                ? true : [$p, $display, $raw];"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "to_array_includes_ancestors_and_terms",
        &format!(
            r#"{SEED}
            $p = get_post($id);
            $a = $p->to_array();
            $keys = array_keys($a);
            return array_slice($keys, 0, 24) === {PROPERTIES}
                && ['ancestors', 'page_template', 'post_category', 'tags_input'] === array_slice($keys, 24)
                && [$parent] === $a['ancestors'] && 'tpl.php' === $a['page_template'] && $id === $a['ID']
                ? true : $a;"#
        ),
    );
    if !ok {
        std::process::exit(1);
    }
}
