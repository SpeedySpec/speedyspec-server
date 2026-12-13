//! The worker drops natively declared functions from the release's files as they compile: stock WordPress files that
//! declare what the runtime declares load as written, while plugin code (`wp-content`, the site's or the release's)
//! is never stripped and still fatals with "Cannot redeclare".

mod support;

use std::path::{Path, PathBuf};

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

/// What a request produced, stdout and stderr together.
fn text(answer: &support::Answer) -> String {
    let mut text = answer.stdout.clone();
    for record in &answer.stderr {
        text.push_str(&String::from_utf8_lossy(record));
    }
    text
}

/// A probe under the site's `wp-content` that requires every `wp-includes` file `wp-settings.php` requires (in its
/// order, without running the rest of it: there is no database), then `file` from the stock release, then reports
/// whether each of `natives` is still the runtime's internal function.
///
/// `utf8.php` is left out: it declares `wp_is_valid_utf8()` and `wp_scrub_utf8()` inside
/// `if ( extension_loaded( 'mbstring' ) ) :`, a conditional declaration the strip keeps by design, while the utf8
/// area's facade declares both, so it still fatals with "Cannot redeclare".
fn probe(site: &Path, release: &Path, name: &str, file: &str, natives: &[&str]) -> PathBuf {
    let checks: Vec<String> = natives
        .iter()
        .map(|f| format!("'{f}' => (new ReflectionFunction('{f}'))->isInternal()"))
        .collect();
    let script = site.join("wp-content").join(name);
    std::fs::write(
        &script,
        format!(
            "<?php\ndefine('ABSPATH', {abspath});\ndefine('WPINC', 'wp-includes');\ndefine('WP_ADMIN', true);\n\
             preg_match_all(\"/^require(?:_once)? ABSPATH \\. WPINC \\. '([^']+)';/m\", \
             file_get_contents(ABSPATH . 'wp-settings.php'), $m);\n\
             foreach (array_diff($m[1], ['/utf8.php']) as $inc) {{ require_once ABSPATH . WPINC . $inc; }}\n\
             require_once ABSPATH . '{file}';\necho 'loaded:', json_encode([{checks}]);\n",
            abspath = quote(&release.join("")),
            checks = checks.join(", "),
        ),
    )
    .unwrap();
    script
}

/// A site directory (canonical) with an empty `wp-content/plugins`.
fn site(dir: &Path) -> PathBuf {
    let site = std::fs::canonicalize(dir).unwrap().join("site");
    std::fs::create_dir_all(site.join("wp-content/plugins")).unwrap();
    site
}

#[tokio::test(flavor = "current_thread")]
async fn stock_admin_files_load_over_the_natives() {
    let release = stock_release();
    let dir = tempfile::tempdir().unwrap();
    let site = site(dir.path());
    let admin = probe(
        &site,
        &release,
        "admin.php",
        "wp-admin/includes/admin.php",
        &["add_menu_page"],
    );
    // A plugin that declares a native's name still collides, as in stock WordPress.
    std::fs::write(
        site.join("wp-content/plugins/clash.php"),
        "<?php\nfunction add_menu_page() {}\n",
    )
    .unwrap();
    let clash = site.join("wp-content/clash.php");
    std::fs::write(
        &clash,
        "<?php\nrequire WP_CONTENT_DIR . '/plugins/clash.php';\necho 'clash loaded';\n",
    )
    .unwrap();

    let mut worker = support::spawn(dir.path(), &release, Some(&site), &[]);
    worker.ready().await;
    let answer = text(&worker.get(&admin, "/wp-content/admin.php").await);
    assert!(
        answer.contains(r#"loaded:{"add_menu_page":true}"#),
        "{answer}"
    );
    let answer = text(&worker.get(&clash, "/wp-content/clash.php").await);
    assert!(answer.contains("Cannot redeclare"), "{answer}");
    assert!(!answer.contains("clash loaded"), "{answer}");
}

/// The deferred plugins scenario (ruling R23): the admin's stock `plugin.php` loads over the native plugin API, which
/// the worker declares when it has a database. Needs the test MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`); no tables are
/// read.
#[tokio::test(flavor = "current_thread")]
async fn stock_plugin_file_loads_over_the_native_plugin_api() {
    let Some(env) = support::mysql_env("nativestrip_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let release = stock_release();
    let dir = tempfile::tempdir().unwrap();
    let site = site(dir.path());
    let plugins = probe(
        &site,
        &release,
        "plugins.php",
        "wp-admin/includes/plugin.php",
        &["activate_plugin", "get_plugins", "validate_active_plugins"],
    );
    let admin = probe(
        &site,
        &release,
        "admin.php",
        "wp-admin/includes/admin.php",
        &["add_menu_page", "get_plugin_data"],
    );
    let mut worker = support::spawn(dir.path(), &release, Some(&site), &env);
    worker.ready().await;
    let answer = text(&worker.get(&plugins, "/wp-content/plugins.php").await);
    assert!(
        answer.contains(
            r#"loaded:{"activate_plugin":true,"get_plugins":true,"validate_active_plugins":true}"#
        ),
        "{answer}"
    );
    let answer = text(&worker.get(&admin, "/wp-content/admin.php").await);
    assert!(
        answer.contains(r#"loaded:{"add_menu_page":true,"get_plugin_data":true}"#),
        "{answer}"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn the_release_wp_content_is_never_stripped() {
    // A release without a site directory keeps its plugins under the release itself.
    let dir = tempfile::tempdir().unwrap();
    let release = support::release(
        dir.path(),
        "release",
        "<?php\nrequire __DIR__ . '/wp-admin/includes/menu.php';\necho 'core loaded|';\n\
         require __DIR__ . '/wp-content/plugins/clash.php';\necho 'plugin loaded';\n",
    );
    std::fs::create_dir_all(release.join("wp-admin/includes")).unwrap();
    std::fs::create_dir_all(release.join("wp-content/plugins")).unwrap();
    let declares = "<?php\nfunction add_menu_page() { return 'user'; }\n";
    std::fs::write(release.join("wp-admin/includes/menu.php"), declares).unwrap();
    std::fs::write(release.join("wp-content/plugins/clash.php"), declares).unwrap();
    let mut worker = support::spawn(dir.path(), &release, None, &[]);
    worker.ready().await;
    let answer = text(&worker.get(&release.join("index.php"), "/").await);
    assert!(answer.contains("core loaded|"), "{answer}");
    assert!(answer.contains("Cannot redeclare"), "{answer}");
    assert!(!answer.contains("plugin loaded"), "{answer}");
}
