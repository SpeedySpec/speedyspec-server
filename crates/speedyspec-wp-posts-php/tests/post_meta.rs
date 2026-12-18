//! The post meta wrappers (post.php), each a native call into the meta area:
//!
//! - `add_post_meta_on_a_revision_writes_the_parent`: `add_post_meta()`, `update_post_meta()` and
//!   `delete_post_meta()` on a revision's id act on its parent, as stock's `wp_is_post_revision()` redirect does.
//! - `get_post_meta_reads_the_revision_itself`: `get_post_meta()` reads the id as given, revision or not.
//! - `single_missing_key`: a key the post lacks reads `''` with `$single`, `array()` without.
//! - `custom_values_missing_key_is_null`: `get_post_custom_values()` of a key the post lacks is `null`.
//!
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_posts_meta`).

mod support;

use support::yes;

/// A post and a revision of it.
const SEED: &str = r#"
$parent = wp_insert_post(['post_title' => 'Parent', 'post_status' => 'publish']);
$revision = wp_insert_post(['post_title' => 'Parent', 'post_type' => 'revision', 'post_status' => 'inherit',
    'post_parent' => $parent, 'post_name' => $parent . '-revision-v1']);
"#;

fn main() {
    let Some(url) = support::mysql("posts_meta") else {
        return;
    };
    let (_release, root) = support::prepared_with("posts-meta", true);
    let (php, _container) = support::boot_with(&url, false, true);
    let setup = support::write_setup_code(&root);
    let mut ok = true;
    ok &= yes(
        &php,
        &setup,
        "add_post_meta_on_a_revision_writes_the_parent",
        &format!(
            r#"{SEED}
            $added = add_post_meta($revision, 'k', 'v');
            $after_add = [get_post_meta($parent, 'k'), get_post_meta($revision, 'k')];
            update_post_meta($revision, 'k', 'w');
            $after_update = [get_post_meta($parent, 'k'), get_post_meta($revision, 'k')];
            delete_post_meta($revision, 'k');
            $after_delete = [get_post_meta($parent, 'k'), get_post_meta($revision, 'k')];
            $got = [is_int($added), $after_add, $after_update, $after_delete];
            $want = [true, [['v'], []], [['w'], []], [[], []]];
            return $want === $got ? true : $got;"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "get_post_meta_reads_the_revision_itself",
        &format!(
            r#"{SEED}
            add_metadata('post', $revision, 'own', 'revision value');
            add_metadata('post', $parent, 'own', 'parent value');
            $got = [get_post_meta($revision, 'own', true), get_post_meta($parent, 'own', true)];
            return ['revision value', 'parent value'] === $got ? true : $got;"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "single_missing_key",
        &format!(
            r#"{SEED}
            $got = [get_post_meta($parent, 'missing', true), get_post_meta($parent, 'missing', false)];
            return ['', []] === $got ? true : $got;"#
        ),
    );
    ok &= yes(
        &php,
        &setup,
        "custom_values_missing_key_is_null",
        &format!(
            r#"{SEED}
            add_post_meta($parent, 'present', 'here');
            $got = [get_post_custom_values('missing', $parent), get_post_custom_values('present', $parent)];
            return [null, ['here']] === $got ? true : $got;"#
        ),
    );
    if !ok {
        std::process::exit(1);
    }
}
