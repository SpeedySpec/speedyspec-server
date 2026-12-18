//! The release copy the native area runs beside: `class-wp-meta-query.php`, `class-wp-date-query.php`,
//! `class-wp-query.php` and `query.php` declare nothing, `post.php` declares no `get_posts()`-family function, and
//! every other file is the release's own.

use speedyspec_wp_query_php::{
    DATE_QUERY_FILE, DATE_QUERY_STUB, META_QUERY_FILE, META_QUERY_STUB, POST_FILE,
    POST_QUERY_FUNCTIONS, QUERY_CLASS_FILE, QUERY_CLASS_STUB, QUERY_FUNCTIONS_FILE,
    QUERY_FUNCTIONS_STUB, check_prepared_release, prepare_release, strip_post_query_functions,
};

fn check(failures: &mut usize, name: &str, ok: bool, detail: impl std::fmt::Debug) {
    if ok {
        println!("ok: {name}");
    } else {
        eprintln!("FAIL: {name}: {detail:?}");
        *failures += 1;
    }
}

fn main() {
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("meta-query"))
            .expect("the pinned release");
    let mut failures = 0;
    for (file, class) in [
        (META_QUERY_FILE, "class WP_Meta_Query"),
        (DATE_QUERY_FILE, "class WP_Date_Query"),
        (QUERY_CLASS_FILE, "class WP_Query"),
        (QUERY_FUNCTIONS_FILE, "function have_posts("),
        (POST_FILE, "function get_posts("),
    ] {
        let source = std::fs::read_to_string(release.join(file)).expect("the release's file");
        check(
            &mut failures,
            &format!("the release declares {class}"),
            source.contains(class),
            file,
        );
    }

    let out = std::env::temp_dir().join(format!("speedyspec-query-release-{}", std::process::id()));
    let root = prepare_release(&release, &out.join("wordpress")).expect("the copy prepares");
    for (file, stub, class) in [
        (META_QUERY_FILE, META_QUERY_STUB, "class WP_Meta_Query"),
        (DATE_QUERY_FILE, DATE_QUERY_STUB, "class WP_Date_Query"),
        (QUERY_CLASS_FILE, QUERY_CLASS_STUB, "class WP_Query"),
        (QUERY_FUNCTIONS_FILE, QUERY_FUNCTIONS_STUB, "function "),
    ] {
        let text = std::fs::read_to_string(root.join(file)).expect("the stub");
        check(
            &mut failures,
            &format!("prepare_release_leaves_no_{}", class.replace(' ', "_")),
            text == stub && !text.contains(class),
            &text,
        );
        let php = std::env::var("PHP").unwrap_or_else(|_| "php".into());
        let lint = std::process::Command::new(&php)
            .arg("-l")
            .arg(root.join(file))
            .output()
            .expect("php -l runs");
        check(
            &mut failures,
            &format!("{file} is valid PHP"),
            lint.status.success(),
            String::from_utf8_lossy(&lint.stdout),
        );
    }
    // post.php without the four, each with its docblock, and nothing else.
    let original = std::fs::read_to_string(release.join(POST_FILE)).expect("post.php");
    let post = std::fs::read_to_string(root.join(POST_FILE)).expect("the copy's post.php");
    check(
        &mut failures,
        "prepare_release_strips_the_get_posts_family",
        POST_QUERY_FUNCTIONS.iter().all(|name| {
            original.contains(&format!("\nfunction {name}("))
                && !post.contains(&format!("function {name}("))
        }) && post.contains("\nfunction get_post(")
            && post.contains("\nfunction wp_insert_post(")
            && !post.contains(
                "Retrieves an array of the latest posts, or posts matching the given criteria.",
            ),
        "post.php still declares one of the four, or lost another function",
    );
    // Only the four functions' lines (and their docblocks) went.
    let kept: Vec<&str> = post.lines().collect();
    let mut rest = original.lines();
    check(
        &mut failures,
        "post.php keeps every other line in order",
        kept.iter().all(|line| rest.any(|l| l == *line))
            && original.lines().count() - kept.len() > 200,
        original.lines().count() - kept.len(),
    );
    let php = std::env::var("PHP").unwrap_or_else(|_| "php".into());
    let lint = std::process::Command::new(&php)
        .arg("-l")
        .arg(root.join(POST_FILE))
        .output()
        .expect("php -l runs");
    check(
        &mut failures,
        "post.php is valid PHP",
        lint.status.success(),
        String::from_utf8_lossy(&lint.stdout),
    );
    // A copy already stripped (as a second preparation finds it) is left as it is; a half-stripped one is refused.
    check(
        &mut failures,
        "stripping again changes nothing",
        strip_post_query_functions(&post).as_deref() == Ok(post.as_str()),
        "",
    );
    let half = original.replacen("\nfunction get_pages(", "\nfunction speedyspec_gone(", 1);
    check(
        &mut failures,
        "a post.php with some of the get_posts() family is refused",
        strip_post_query_functions(&half).is_err(),
        "",
    );
    // A copy the previous release prepared (the get_posts() family gone, the MIME helpers declared) loses the
    // helpers too, as an upgraded worker finds it.
    let mime_helpers = |text: &str| {
        ["wp_match_mime_types", "wp_post_mime_type_where"]
            .iter()
            .any(|name| text.contains(&format!("\nfunction {name}(")))
    };
    let mut earlier = original.clone();
    for name in &POST_QUERY_FUNCTIONS[..4] {
        earlier = earlier.replacen(
            &format!("\nfunction {name}("),
            &format!("\nfunction speedyspec_{name}("),
            1,
        );
    }
    let upgraded = strip_post_query_functions(&earlier);
    check(
        &mut failures,
        "a copy the previous release prepared loses the MIME helpers",
        mime_helpers(&earlier) && upgraded.as_deref().is_ok_and(|text| !mime_helpers(text)),
        upgraded.as_ref().err(),
    );
    // The post.php stripped is the copy's: a function another area stripped stays stripped.
    let mirror_post = post.replacen(
        "\nfunction get_post_ancestors(",
        "\nfunction speedyspec_kept_ancestors(",
        1,
    );
    // Never written through a link (a copy whose post.php was not rewritten still links to the shared release).
    let held = root.join(POST_FILE);
    assert!(
        !held.symlink_metadata().unwrap().file_type().is_symlink(),
        "the prepared post.php is a file of the copy's own"
    );
    std::fs::remove_file(&held).unwrap();
    std::fs::write(
        &held,
        original.replacen(
            "\nfunction get_post_ancestors(",
            "\nfunction speedyspec_kept_ancestors(",
            1,
        ),
    )
    .unwrap();
    prepare_release(&release, &out.join("wordpress"))
        .expect("the copy prepares over another area's post.php");
    check(
        &mut failures,
        "prepare_release_strips_the_copys_post_php",
        std::fs::read_to_string(root.join(POST_FILE)).unwrap() == mirror_post,
        "",
    );
    // The order check: a copy prepared last by this crate passes; posts-php's preparation after it (which rewrites
    // post.php from the release's own text, as `ReleaseMirror::read` reads the release) puts the family back and
    // is refused, naming the order.
    check(
        &mut failures,
        "check_prepared_release_passes_a_copy_prepared_last",
        check_prepared_release(&root).is_ok(),
        check_prepared_release(&root),
    );
    let mirror = speedyspec_compat::ReleaseMirror::new(&release, &out.join("wordpress")).unwrap();
    mirror
        .write(POST_FILE, &mirror.read(POST_FILE).unwrap())
        .unwrap();
    let refused = check_prepared_release(&root);
    check(
        &mut failures,
        "check_prepared_release_refuses_posts_prepared_after_query",
        refused.as_ref().is_err_and(|e| {
            e.contains("get_children(), get_posts(), wp_get_recent_posts(), get_pages()")
                && e.contains("prepare posts-php's release before query-php's")
        }),
        &refused,
    );
    prepare_release(&release, &out.join("wordpress")).expect("the copy prepares again");
    // Every other file is the release's own.
    let settings = std::fs::read_to_string(root.join("wp-settings.php")).expect("wp-settings.php");
    check(
        &mut failures,
        "wp-settings.php is the release's own",
        settings == std::fs::read_to_string(release.join("wp-settings.php")).unwrap()
            && settings.contains("class-wp-meta-query.php")
            && settings.contains("class-wp-date-query.php"),
        "wp-settings.php differs",
    );
    // A copy already prepared is reused, its stubs rewritten.
    std::fs::remove_file(root.join(META_QUERY_FILE)).unwrap();
    std::fs::write(root.join(META_QUERY_FILE), "<?php // stale\n").unwrap();
    prepare_release(&release, &out.join("wordpress")).expect("the copy prepares again");
    check(
        &mut failures,
        "a stale stub is rewritten",
        std::fs::read_to_string(root.join(META_QUERY_FILE)).unwrap() == META_QUERY_STUB,
        "stale",
    );
    let _ = std::fs::remove_dir_all(&out);
    if failures > 0 {
        std::process::exit(1);
    }
}
