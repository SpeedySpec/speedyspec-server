//! The worker drops natively declared functions from the release's files as they compile: stock WordPress files that
//! declare what the runtime declares load as written, while plugin code (`wp-content`, the site's or the release's)
//! is never stripped and still fatals with "Cannot redeclare", nor is `wp-config.php`. The roots follow the
//! release's `php.document_root`.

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
/// whether each of `natives` is still the runtime's internal function. `utf8.php` is among them: it declares
/// `wp_is_valid_utf8()` and `wp_scrub_utf8()` in both branches of `if ( extension_loaded( 'mbstring' ) ) :`, and
/// those are stripped too, as the utf8 area declares both.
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
             foreach ($m[1] as $inc) {{ require_once ABSPATH . WPINC . $inc; }}\n\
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

/// Lays out a WordPress tree at `tree` whose core file, plugin and `wp-config.php` each declare `add_menu_page()`,
/// starts a worker on `release` without a site directory, and checks that only the core file is stripped.
async fn only_core_is_stripped(dir: &Path, release: &Path, tree: &Path) {
    let declares = "<?php\nfunction add_menu_page() { return 'user'; }\n";
    for file in [
        "wp-admin/includes/menu.php",
        "wp-content/plugins/clash.php",
        "wp-config.php",
    ] {
        let path = tree.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, declares).unwrap();
    }
    let script = |name: &str, file: &str| {
        let path = tree.join(name);
        std::fs::write(
            &path,
            format!("<?php\nrequire __DIR__ . '/{file}';\necho '{name} loaded';\n"),
        )
        .unwrap();
        path
    };
    let core = script("core.php", "wp-admin/includes/menu.php");
    let plugin = script("plugin.php", "wp-content/plugins/clash.php");
    let config = script("config.php", "wp-config.php");
    let mut worker = support::spawn(dir, release, None, &[]);
    worker.ready().await;
    let answer = text(&worker.get(&core, "/core.php").await);
    assert!(answer.contains("core.php loaded"), "{answer}");
    // The release's own wp-content (a release without a site directory keeps its plugins there).
    let answer = text(&worker.get(&plugin, "/plugin.php").await);
    assert!(answer.contains("Cannot redeclare"), "{answer}");
    assert!(!answer.contains("plugin.php loaded"), "{answer}");
    // A fatal error ends the worker after its request: the wp-config.php check gets a fresh one.
    drop(worker);
    let mut worker = support::spawn(dir, release, None, &[]);
    worker.ready().await;
    let answer = text(&worker.get(&config, "/config.php").await);
    assert!(answer.contains("Cannot redeclare"), "{answer}");
    assert!(!answer.contains("config.php loaded"), "{answer}");
}

#[tokio::test(flavor = "current_thread")]
async fn the_release_wp_content_and_wp_config_are_never_stripped() {
    let dir = tempfile::tempdir().unwrap();
    let release = support::release(dir.path(), "release", "<?php\n");
    only_core_is_stripped(dir.path(), &release, &release).await;
}

/// A release whose `php.document_root` is `public`: the WordPress tree is `release/public`, and its `wp-content` and
/// `wp-config.php` are left alone.
#[tokio::test(flavor = "current_thread")]
async fn the_roots_follow_the_document_root() {
    let dir = tempfile::tempdir().unwrap();
    let release = dir.path().join("release");
    let tree = release.join("public");
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join("index.php"), "<?php\n").unwrap();
    std::fs::write(
        release.join("speedyspec-release.json"),
        r#"{"app":"test","version":"1.0.0","kind":"php","php":{"document_root":"public"}}"#,
    )
    .unwrap();
    only_core_is_stripped(dir.path(), &release, &tree).await;
}

/// A stock `wp-settings.php` runs over the natives as far as a site without tables lets it: through every file it
/// requires before `wp_not_installed()` (`compat-utf8.php`, `utf8.php`, `formatting.php`, `functions.php`,
/// `default-filters.php` and the rest), to the redirect to `wp-admin/install.php`. Needs the test MySQL
/// (`SPEEDYSPEC_TEST_MYSQL_URL`); the prefix has no tables, and none are created.
#[tokio::test(flavor = "current_thread")]
async fn stock_wp_settings_runs_until_the_install_check() {
    let Some(env) = support::mysql_env("nativestrip_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let release = stock_release();
    let dir = tempfile::tempdir().unwrap();
    let site = site(dir.path());
    let script = site.join("wp-content/settings.php");
    std::fs::write(
        &script,
        format!(
            "<?php\ndefine('ABSPATH', {abspath});\n$table_prefix = 'nativestrip_';\n\
             require ABSPATH . 'wp-settings.php';\necho 'settings loaded';\n",
            abspath = quote(&release.join("")),
        ),
    )
    .unwrap();
    let mut worker = support::spawn(dir.path(), &release, Some(&site), &env);
    worker.ready().await;
    let answer = worker.get(&script, "/wp-content/settings.php").await;
    let all = text(&answer);
    assert_eq!(answer.status(), 302, "{all}");
    assert!(
        answer
            .headers()
            .iter()
            .any(|h| h.starts_with("Location: ") && h.ends_with("/wp-admin/install.php")),
        "{all}"
    );
    assert!(!all.contains("Cannot redeclare"), "{all}");
}
