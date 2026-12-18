//! The worker declares the HTML API's native classes (the html area), and stock WordPress's html-api files, which
//! declare the same classes, load over them: the release's class declarations are stripped as they compile, so the
//! classes stay the runtime's own.

mod support;

use std::path::{Path, PathBuf};

/// The native html classes, as `wp-includes/html-api` declares them.
const CLASSES: &[(&str, &str)] = &[
    (
        "WP_HTML_Attribute_Token",
        "class-wp-html-attribute-token.php",
    ),
    ("WP_HTML_Span", "class-wp-html-span.php"),
    (
        "WP_HTML_Text_Replacement",
        "class-wp-html-text-replacement.php",
    ),
    ("WP_HTML_Decoder", "class-wp-html-decoder.php"),
    ("WP_HTML_Doctype_Info", "class-wp-html-doctype-info.php"),
    ("WP_HTML_Token", "class-wp-html-token.php"),
    ("WP_HTML_Stack_Event", "class-wp-html-stack-event.php"),
    (
        "WP_HTML_Unsupported_Exception",
        "class-wp-html-unsupported-exception.php",
    ),
];

/// The pinned stock WordPress release (7.2-RC2), fetched once by speedyspec-compat.
fn stock_release() -> PathBuf {
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("plugin-headers"))
            .expect("the pinned release");
    std::fs::canonicalize(release).unwrap()
}

/// A PHP string literal.
fn quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "\\'"))
}

#[tokio::test(flavor = "current_thread")]
async fn stock_html_api_files_load_over_the_native_classes() {
    let release = stock_release();
    let dir = tempfile::tempdir().unwrap();
    let site = std::fs::canonicalize(dir.path()).unwrap().join("site");
    std::fs::create_dir_all(site.join("wp-content/plugins")).unwrap();

    let requires: String = CLASSES
        .iter()
        .map(|(_, file)| format!("require_once ABSPATH . 'wp-includes/html-api/{file}';\n"))
        .collect();
    let checks: Vec<String> = CLASSES
        .iter()
        .map(|(class, _)| format!("'{class}' => (new ReflectionClass('{class}'))->isInternal()"))
        .collect();
    let probe = site.join("wp-content/html.php");
    std::fs::write(
        &probe,
        format!(
            "<?php\ndefine('ABSPATH', {abspath});\n{requires}\
             echo 'loaded:', json_encode([{checks}]), ':', WP_HTML_Decoder::decode_text_node('a &amp; b');\n",
            abspath = quote(&release.join("")),
            checks = checks.join(", "),
        ),
    )
    .unwrap();

    let mut worker = support::spawn(dir.path(), &release, Some(&site), &[]);
    worker.ready().await;
    let answer = worker.get(&probe, "/wp-content/html.php").await;
    let expected: Vec<String> = CLASSES
        .iter()
        .map(|(class, _)| format!("\"{class}\":true"))
        .collect();
    let expected = format!("loaded:{{{}}}:a & b", expected.join(","));
    assert!(answer.stdout.contains(&expected), "{}", answer.stdout);
}
