//! The release copy the native post functions run beside: `post.php` loses the 141 ported functions and keeps only
//! the six the query area declares (`speedyspec-wp-query-php`'s `POST_QUERY_FUNCTIONS`), which its preparation
//! strips after this one; together the two areas declare all 147, and it still parses. `class-wp-post.php` and
//! `class-wp-post-type.php` are stubs. The mirror strips every ported function, the writers included.

use speedyspec_wp_posts_php::{
    CLASS_FILE, CLASS_STUB, FORMAT_FUNCTIONS, FORMATS_FILE, FORMATS_STUB, PORTED_FUNCTIONS,
    POST_TYPE_CLASS_FILE, POST_TYPE_CLASS_STUB, prepare_release, strip_ported,
};

fn release() -> std::path::PathBuf {
    speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("posts-read"))
        .expect("the pinned release")
}

/// The post callbacks and rules that are native (Task 4 of the query seam's phase 2).
const CALLBACKS: &[&str] = &[
    "is_post_publicly_viewable",
    "is_post_embeddable",
    "use_block_editor_for_post",
    "use_block_editor_for_post_type",
    "wp_check_for_changed_slugs",
    "wp_check_for_changed_dates",
    "wp_create_initial_post_meta",
    "wp_untrash_post_set_previous_status",
    "wp_after_insert_post",
    "wp_resolve_post_date",
    "wp_unique_post_slug",
    "wp_add_trashed_suffix_to_post_name_for_trashed_posts",
    "wp_add_trashed_suffix_to_post_name_for_post",
];

/// The functions of `post.php` posts-php's preparation keeps: the query area's.
const KEPT: [&str; 6] = speedyspec_wp_query_php::POST_QUERY_FUNCTIONS;

/// The writers and their default callbacks, which the release copy must not declare.
const WRITERS: &[&str] = &[
    "set_post_type",
    "wp_insert_post",
    "wp_update_post",
    "wp_transition_post_status",
    "_transition_post_status",
    "_future_post_hook",
    "_publish_post_hook",
    "wp_check_post_hierarchy_for_loops",
    "stick_post",
    "unstick_post",
    "wp_delete_post",
    "_reset_front_page_settings_for_post",
    "_reset_privacy_policy_page_for_post",
    "wp_trash_post",
    "wp_untrash_post",
    "wp_publish_post",
    "check_and_publish_future_post",
    "add_ping",
    "wp_delete_auto_drafts",
];

#[test]
fn strips_exactly_the_ported_functions() {
    let release = release();
    let source = std::fs::read_to_string(release.join("wp-includes/post.php")).unwrap();
    let stripped = strip_ported(&source).unwrap();
    assert_eq!(PORTED_FUNCTIONS.len(), 141);
    for name in WRITERS.iter().chain(CALLBACKS) {
        assert!(PORTED_FUNCTIONS.contains(name), "{name} is not ported");
    }
    for name in PORTED_FUNCTIONS {
        assert!(
            !stripped.contains(&format!("\nfunction {name}(")),
            "{name} is still declared"
        );
    }
    for name in &KEPT {
        assert!(
            stripped.contains(&format!("\nfunction {name}(")),
            "{name} was removed"
        );
    }
    let declared = |text: &str| text.matches("\nfunction ").count();
    assert_eq!(
        declared(&source) - declared(&stripped),
        PORTED_FUNCTIONS.len()
    );

    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    assert!(root.join("wp-includes/functions.php").exists());
    assert_eq!(
        std::fs::read_to_string(root.join("wp-includes/post.php")).unwrap(),
        stripped
    );
    let php = std::env::var("PHP").unwrap_or_else(|_| "php".into());
    let lint = std::process::Command::new(&php)
        .arg("-l")
        .arg(root.join("wp-includes/post.php"))
        .output()
        .unwrap();
    assert!(
        lint.status.success(),
        "post.php: {}",
        String::from_utf8_lossy(&lint.stdout)
    );
}

#[test]
fn preparations_chain_in_one_copy() {
    let release = release();
    let out = tempfile::tempdir().unwrap();
    let dir = out.path().join("wordpress");
    speedyspec_wp_meta_php::prepare_release(&release, &dir).unwrap();
    let root = prepare_release(&release, &dir).unwrap();
    let meta = std::fs::read_to_string(root.join("wp-includes/meta.php")).unwrap();
    assert!(
        !meta.contains("\nfunction get_metadata("),
        "meta.php was linked back"
    );
    let post = std::fs::read_to_string(root.join("wp-includes/post.php")).unwrap();
    assert!(!post.contains("\nfunction get_post("));
    for name in WRITERS {
        assert!(
            !post.contains(&format!("\nfunction {name}(")),
            "the mirror still declares {name}"
        );
    }
    assert!(post.contains("\nfunction get_posts("));
}

#[test]
fn a_stale_prepared_copy_is_rewritten() {
    let release = release();
    let source = std::fs::read_to_string(release.join("wp-includes/post.php")).unwrap();
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    let post = root.join("wp-includes/post.php");
    std::fs::write(&post, &source).unwrap();
    prepare_release(&release, &out.path().join("wordpress")).unwrap();
    assert_eq!(
        std::fs::read_to_string(&post).unwrap(),
        strip_ported(&source).unwrap()
    );
}

/// The two areas declare every `post.php` function between them, and after both preparations `post.php` declares
/// none.
#[test]
fn post_php_is_ported_whole() {
    let release = release();
    let source = std::fs::read_to_string(release.join("wp-includes/post.php")).unwrap();
    let declared: Vec<&str> = source
        .lines()
        .filter_map(|l| l.strip_prefix("function "))
        .map(|l| &l[..l.find('(').unwrap()])
        .collect();
    assert_eq!(declared.len(), 147);
    for name in &declared {
        assert!(
            PORTED_FUNCTIONS.contains(name) != KEPT.contains(name),
            "{name} is declared by neither area, or by both"
        );
    }
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    let root = speedyspec_wp_query_php::prepare_release(&release, &root).unwrap();
    let post = std::fs::read_to_string(root.join("wp-includes/post.php")).unwrap();
    assert!(
        !post.contains("\nfunction "),
        "post.php still declares a function"
    );
}

/// The facades declare every ported function with WordPress's own parameters and defaults.
#[test]
fn facades_declare_every_ported_function() {
    let facade = [
        include_str!("../src/post-types.php"),
        include_str!("../src/posts.php"),
        include_str!("../src/post-writes.php"),
        include_str!("../src/post-meta.php"),
        include_str!("../src/post-attachments.php"),
    ]
    .concat();
    let source = std::fs::read_to_string(release().join("wp-includes/post.php")).unwrap();
    for name in PORTED_FUNCTIONS {
        let head = format!("function {name}(");
        let line = |text: &str| -> String {
            let at = text
                .find(&format!("\n{head}"))
                .or_else(|| text.find(&format!(" {head}")))
                .unwrap_or_else(|| panic!("{name} is not declared"));
            let start = text[at..].find(&head).unwrap() + at;
            let end = text[start..].find("\n").unwrap() + start;
            text[start + head.len()..end]
                .trim_end_matches(" {")
                .trim_end_matches('{')
                .replace(' ', "")
        };
        assert_eq!(line(&facade), line(&source), "{name}'s parameters differ");
    }
}

/// The prepared release stubs `class-wp-post-type.php` (the area declares `WP_Post_Type`, post-type-class.php).
#[test]
fn post_type_class_file_is_stubbed() {
    let release = release();
    let source = std::fs::read_to_string(release.join(POST_TYPE_CLASS_FILE)).unwrap();
    assert!(
        source.contains("final class WP_Post_Type {"),
        "the release declares WP_Post_Type"
    );
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    let stub = std::fs::read_to_string(root.join(POST_TYPE_CLASS_FILE)).unwrap();
    assert_eq!(stub, POST_TYPE_CLASS_STUB);
}

/// The prepared release stubs `class-wp-post.php` (the area declares `WP_Post`, post-class.php): the copy declares
/// no class, and it parses.
#[test]
fn class_file_is_stubbed() {
    let release = release();
    let source = std::fs::read_to_string(release.join(CLASS_FILE)).unwrap();
    assert!(
        source.contains("final class WP_Post {"),
        "the release declares WP_Post"
    );
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    let stub = std::fs::read_to_string(root.join(CLASS_FILE)).unwrap();
    assert_eq!(stub, CLASS_STUB);
    assert!(!stub.contains("class "), "the stub declares a class");
    let php = std::env::var("PHP").unwrap_or_else(|_| "php".into());
    let lint = std::process::Command::new(&php)
        .arg("-l")
        .arg(root.join(CLASS_FILE))
        .output()
        .unwrap();
    assert!(
        lint.status.success(),
        "class-wp-post.php: {}",
        String::from_utf8_lossy(&lint.stdout)
    );
}

/// The prepared release stubs `post-formats.php`, whose every function the area declares (post-formats.php) with
/// WordPress's parameters and defaults.
#[test]
fn post_formats_file_is_stubbed_and_declared() {
    let release = release();
    let source = std::fs::read_to_string(release.join(FORMATS_FILE)).unwrap();
    let declared: Vec<&str> = source
        .lines()
        .filter_map(|l| l.strip_prefix("function "))
        .map(|l| &l[..l.find('(').unwrap()])
        .collect();
    assert_eq!(declared, FORMAT_FUNCTIONS);
    let facade = include_str!("../src/post-formats.php");
    let params = |text: &str, name: &str| -> String {
        let head = format!("function {name}(");
        let start = text
            .find(&head)
            .unwrap_or_else(|| panic!("{name} is not declared"))
            + head.len();
        let end = text[start..].find('\n').unwrap() + start;
        text[start..end]
            .trim_end_matches(" {")
            .trim_end_matches('{')
            .replace(' ', "")
    };
    for name in FORMAT_FUNCTIONS {
        assert_eq!(
            params(facade, name),
            params(&source, name),
            "{name}'s parameters differ"
        );
    }
    let out = tempfile::tempdir().unwrap();
    let root = prepare_release(&release, &out.path().join("wordpress")).unwrap();
    assert_eq!(
        std::fs::read_to_string(root.join(FORMATS_FILE)).unwrap(),
        FORMATS_STUB
    );
}
