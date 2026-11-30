//! The release copy the native classes run beside: `class-wp-meta-query.php` and `class-wp-date-query.php` declare
//! nothing, and every other file is the release's own, `class-wp-query.php` (and its `class WP_Query`) included.

use speedyspec_wp_query_php::{
    DATE_QUERY_FILE, DATE_QUERY_STUB, META_QUERY_FILE, META_QUERY_STUB, prepare_release,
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
    // WP_Query is not native yet (phase 4 declares it), so the copy keeps stock's class.
    let query = std::fs::read_to_string(root.join("wp-includes/class-wp-query.php"))
        .expect("class-wp-query.php");
    check(
        &mut failures,
        "prepare_release_keeps_class_WP_Query",
        query.contains("class WP_Query")
            && query
                == std::fs::read_to_string(release.join("wp-includes/class-wp-query.php")).unwrap(),
        "class-wp-query.php differs",
    );
    // The run side is not native as a class either: stock's get_posts() and its private set_found_posts() stay, so the
    // run natives' tests call them on stock's objects.
    check(
        &mut failures,
        "prepare_release_keeps_stock_get_posts",
        query.contains("\tpublic function get_posts() {")
            && query.contains("\tprivate function set_found_posts( $query_vars, $limits ) {")
            && query.contains("\tpublic function query( $query ) {"),
        "get_posts(), set_found_posts() or query() is missing",
    );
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
