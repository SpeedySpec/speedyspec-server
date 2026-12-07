//! `validate_file()`, the list query a plugin write returns to, and the Plugins list location.

mod support;

use std::collections::BTreeMap;

use speedyspec_admin_extensions::{list_query, plugin_list_location, scalar_query, validate_file};
use speedyspec_operation_contracts::Value;

use support::{ADMIN, World, s};

/// WordPress's own `data_validate_file` table (`tests/phpunit/tests/functions.php` at the pin; `null` is `""` here),
/// then Review Focus 2's paths.
#[test]
fn validate_file_matches_wordpress() {
    let table: &[(&str, &[&str], u8)] = &[
        // Allowed files.
        ("", &[], 0),
        (" ", &[], 0),
        (".", &[], 0),
        ("..", &[], 0),
        ("./", &[], 0),
        ("foo.ext", &["foo.ext"], 0),
        ("dir/foo.ext", &[], 0),
        ("foo..ext", &[], 0),
        ("dir/dir/../", &[], 0),
        // Directory traversal.
        ("../", &[], 1),
        ("../../", &[], 1),
        ("../file.ext", &[], 1),
        ("../dir/../", &[], 1),
        ("/dir/dir/../../", &[], 1),
        ("/dir/dir/../../", &["/dir/dir/../../"], 1),
        // Windows drives.
        ("c:", &[], 2),
        ("C:/WINDOWS/system32", &["C:/WINDOWS/system32"], 2),
        // A Windows path with an allowed file.
        (
            "Apache24\\htdocs\\wordpress/wp-content/themes/twentyten/style.css",
            &["Apache24\\htdocs\\wordpress/wp-content/themes/twentyten/style.css"],
            0,
        ),
        // Windows UNC and device paths.
        ("//system07/C$/", &[], 2),
        ("//Server2/Share/Test/Foo.txt", &[], 2),
        ("//127.0.0.1/c$/temp/test-file.txt", &[], 2),
        ("//./c:/temp/test-file.txt", &[], 2),
        ("//?/c:/temp/test-file.txt", &[], 2),
        ("//./UNC/LOCALHOST/c$/temp/test-file.txt", &[], 2),
        ("\\\\system07\\C$\\", &[], 2),
        ("//", &[], 2),
        ("//system07/C$/foo.php", &["//system07/C$/foo.php"], 2),
        // Absolute POSIX paths are not rejected.
        ("/etc/passwd", &[], 0),
        ("/Server2/Share/Test/Foo.txt", &[], 0),
        ("/", &[], 0),
        ("//home/user/file.php", &[], 2),
        // Stream wrappers.
        ("php://memory", &[], 0),
        ("file:///tmp/test-file.txt", &[], 0),
        ("myapp://foo/bar", &[], 0),
        // Disallowed files.
        ("foo.ext", &["bar.ext"], 3),
        ("foo.ext", &[".ext"], 3),
        ("path/foo.ext", &["foo.ext"], 3),
        // Review Focus 2.
        ("../../wp-config.php", &[], 1),
        ("C:/x.php", &[], 2),
        ("C:\\x.php", &[], 2),
        ("akismet/../../x.php", &[], 1),
        ("../wp-config.php", &[], 1),
        ("./akismet.php", &[], 0),
        ("twentytwenty/../x", &[], 1),
        ("akismet/akismet.php", &["hello.php"], 3),
        ("akismet/akismet.php", &[], 0),
    ];
    for (file, allowed, expected) in table {
        let allowed: Vec<String> = allowed.iter().map(|a| (*a).to_owned()).collect();
        assert_eq!(
            validate_file(file, &allowed),
            *expected,
            "validate_file({file:?}, {allowed:?})"
        );
    }
}

fn map(entries: &[(&str, Value)]) -> Value {
    Value::map(entries.iter().map(|(k, v)| (*k, v.clone())))
}

fn strings(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
    entries
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn list_query_keeps_three_scalar_keys() {
    let given = map(&[
        ("plugin_status", s("active")),
        ("paged", Value::Int(2)),
        ("s", s("x")),
        ("foo", s("y")),
        ("bar", Value::List(vec![Value::Int(1)])),
    ]);
    assert_eq!(
        list_query(Some(&given)),
        strings(&[("paged", "2"), ("plugin_status", "active"), ("s", "x")])
    );

    let booleans = map(&[
        ("s", Value::Bool(true)),
        ("plugin_status", Value::Bool(false)),
    ]);
    assert_eq!(
        list_query(Some(&booleans)),
        strings(&[("plugin_status", ""), ("s", "1")])
    );

    assert!(list_query(None).is_empty());
    assert!(list_query(Some(&s("plugin_status=active"))).is_empty());
}

#[test]
fn scalar_query_casts_scalars_as_php_does() {
    let given = map(&[
        ("", s("empty key")),
        ("null", Value::Null),
        ("float", Value::Float(1.5)),
        ("whole", Value::Float(3.0)),
        ("big", Value::Float(1e25)),
        ("nested", map(&[("a", s("b"))])),
        ("string", s("text")),
    ]);
    assert_eq!(
        scalar_query(Some(&given)),
        strings(&[
            ("big", "1.0E+25"),
            ("float", "1.5"),
            ("string", "text"),
            ("whole", "3"),
        ])
    );

    // A list is an array with integer keys.
    let list = Value::List(vec![s("a"), Value::Null, s("c")]);
    assert_eq!(
        scalar_query(Some(&list)),
        strings(&[("0", "a"), ("2", "c")])
    );
}

#[test]
fn plugin_list_location_defaults() {
    let world = World::new();
    let ports = world.ports();
    let helpers = ports.helpers.as_ref();

    assert_eq!(
        plugin_list_location(helpers, &BTreeMap::new(), &[]),
        format!("{ADMIN}plugins.php?plugin_status=all&paged=1&s=")
    );
    assert_eq!(
        plugin_list_location(helpers, &strings(&[("paged", "0")]), &[]),
        format!("{ADMIN}plugins.php?plugin_status=all&paged=1&s=")
    );
    assert_eq!(
        plugin_list_location(helpers, &strings(&[("paged", "3abc")]), &[]),
        format!("{ADMIN}plugins.php?plugin_status=all&paged=3&s=")
    );
    assert_eq!(
        plugin_list_location(
            helpers,
            &strings(&[("s", "a b&c"), ("plugin_status", "must-use")]),
            &[]
        ),
        format!("{ADMIN}plugins.php?plugin_status=must-use&paged=1&s=a+b%26c")
    );
    assert_eq!(
        plugin_list_location(
            helpers,
            &strings(&[("paged", "2")]),
            &[("activate", "true"), ("plugin", "akismet/akismet.php")]
        ),
        format!(
            "{ADMIN}plugins.php?activate=true&plugin=akismet%2Fakismet.php&plugin_status=all&paged=2&s="
        )
    );
}
