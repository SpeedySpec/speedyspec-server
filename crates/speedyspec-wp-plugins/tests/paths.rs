use speedyspec_wp_plugins::{PluginPaths, dir_path, normalize_path};
use std::path::PathBuf;

fn paths() -> PluginPaths {
    PluginPaths::new(
        PathBuf::from("/srv/wp-content/plugins"),
        PathBuf::from("/srv/wp-content/mu-plugins"),
    )
}

#[test]
fn basename_strips_plugin_dir() {
    assert_eq!(
        paths().basename("/srv/wp-content/plugins/akismet/akismet.php"),
        "akismet/akismet.php"
    );
}

#[test]
fn basename_strips_mu_plugin_dir() {
    assert_eq!(
        paths().basename("/srv/wp-content/mu-plugins/loader.php"),
        "loader.php"
    );
}

#[test]
fn symlinked_plugin_maps_back() {
    let mut p = paths();
    assert!(p.register_realpath(
        "/srv/wp-content/plugins/foo/foo.php",
        Some("/opt/foo/foo.php")
    ));
    assert_eq!(
        p.get("/srv/wp-content/plugins/foo"),
        Some("/opt/foo".to_string())
    );
    assert_eq!(p.basename("/opt/foo/foo.php"), "foo/foo.php");
}

#[test]
fn register_skips_top_level_and_failed_realpath() {
    let mut p = paths();
    assert!(!p.register_realpath("/srv/wp-content/plugins/hello.php", Some("/x/hello.php")));
    assert!(!p.register_realpath("/srv/wp-content/mu-plugins/a.php", Some("/x/a.php")));
    assert!(p.entries().is_empty());
}

#[test]
fn register_same_realpath_records_nothing() {
    let mut p = paths();
    assert!(p.register_realpath(
        "/srv/wp-content/plugins/foo/foo.php",
        Some("/srv/wp-content/plugins/foo/foo.php")
    ));
    assert!(p.entries().is_empty());
}

#[test]
fn set_remove_entries_keep_order() {
    let mut p = paths();
    p.set("/a", "/x");
    p.set("/b", "/y");
    p.set("/a", "/z");
    assert_eq!(
        p.entries(),
        vec![
            ("/a".to_string(), "/z".to_string()),
            ("/b".to_string(), "/y".to_string())
        ]
    );
    p.remove("/a");
    assert_eq!(p.get("/a"), None);
}

#[test]
fn windows_paths_normalize() {
    let mut p = PluginPaths::new(PathBuf::from("c:\\x\\plugins"), PathBuf::from("c:\\x\\mu"));
    assert_eq!(p.basename("C:\\x\\plugins\\a\\a.php"), "a/a.php");
    assert_eq!(normalize_path("c:\\a\\\\b//c"), "C:/a/b/c");
}

#[test]
fn normalize_keeps_leading_double_slash_and_streams() {
    assert_eq!(normalize_path("//server/share//x"), "//server/share/x");
    assert_eq!(normalize_path("phar://a\\b//c"), "phar://a/b/c");
    assert_eq!(normalize_path("nope://a\\b"), "nope:/a/b");
}

#[test]
fn dir_path_cases() {
    assert_eq!(dir_path("/a/b/c.php"), "/a/b/");
    assert_eq!(dir_path("c.php"), "./");
    assert_eq!(dir_path("/c.php"), "/");
}

#[test]
fn failed_realpath_stores_empty_like_dirname_false() {
    let mut p = paths();
    assert!(p.register_realpath("/srv/wp-content/plugins/foo/foo.php", None));
    assert_eq!(p.get("/srv/wp-content/plugins/foo"), Some(String::new()));
    assert!(!p.register_realpath("/srv/wp-content/plugins/hello.php", None));
}

#[test]
fn basename_sorts_the_map_in_place() {
    let mut p = paths();
    p.set("/a", "/aaa");
    p.set("/b", "/zzz");
    p.basename("/x");
    assert_eq!(
        p.entries(),
        vec![
            ("/b".to_string(), "/zzz".to_string()),
            ("/a".to_string(), "/aaa".to_string())
        ]
    );
}

#[test]
fn failed_realpath_prefixes_every_later_path_like_php() {
    // Mirrors PHP: the stored "" makes str_starts_with( $file, "" ) true for every path, so
    // plugin_basename() prepends the failed plugin's directory before stripping the plugins dir.
    let mut p = paths();
    assert!(p.register_realpath("/srv/wp-content/plugins/foo/foo.php", None));
    assert_eq!(
        p.basename("/srv/wp-content/plugins/hello/hello.php"),
        "foo/srv/wp-content/plugins/hello/hello.php"
    );
}
