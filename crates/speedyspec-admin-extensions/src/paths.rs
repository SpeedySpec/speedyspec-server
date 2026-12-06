//! Paths and queries a route reads from its request: `validate_file()` (it fires no hook, so it is Rust), and the
//! scalar list query a write returns to.

use std::collections::BTreeMap;

use speedyspec_operation_contracts::Value;

use crate::value::scalar_string;

/// The stream wrappers PHP registers (`stream_get_wrappers()` of the runtime's static PHP): `wp_is_stream()` keeps
/// their `://` through `wp_normalize_path()`.
const STREAM_WRAPPERS: &[&str] = &[
    "https",
    "ftps",
    "compress.zlib",
    "php",
    "file",
    "glob",
    "data",
    "http",
    "ftp",
    "phar",
];

/// `validate_file( $file, $allowed_files )`: 0 for a path that may be used, 1 for one with a `../` that leaves its
/// directory, 2 for an absolute Windows path (a drive letter, a UNC or device path), 3 for one not in a non-empty
/// `allowed` list. Both sides are compared after `wp_normalize_path()`, and the list is checked before the drive.
/// An absolute POSIX path is 0, as WordPress has it: callers join the path to a trusted directory.
pub fn validate_file(file: &str, allowed: &[String]) -> u8 {
    if file.is_empty() {
        return 0;
    }
    let file = normalize_path(file);
    if file == "../" {
        return 1;
    }
    let parents = file.matches("../").count();
    if parents > 1 || (parents == 1 && !file.ends_with("../")) {
        return 1;
    }
    if !allowed.is_empty() && !allowed.iter().any(|a| normalize_path(a) == file) {
        return 3;
    }
    if file.as_bytes().get(1) == Some(&b':') || file.starts_with("//") {
        return 2;
    }
    0
}

/// `wp_normalize_path( $path )`: a registered stream wrapper's `scheme://` kept, `\` made `/`, each run of `/` after
/// the first character made one (`|(?<=.)/+|`, so a leading `//` stays), and a drive letter upper-cased.
pub(crate) fn normalize_path(path: &str) -> String {
    let (wrapper, rest) = match path.split_once("://") {
        Some((scheme, rest)) if STREAM_WRAPPERS.contains(&scheme) => {
            (&path[..scheme.len() + 3], rest)
        }
        _ => ("", path),
    };
    let rest = rest.replace('\\', "/");
    let bytes = rest.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        // `.` matches any byte but a newline, so a run right after a newline (or at the start) keeps its first slash
        // and the rest of the run is collapsed from the next position.
        if bytes[i] == b'/' && i > 0 && bytes[i - 1] != b'\n' {
            out.push(b'/');
            while bytes.get(i) == Some(&b'/') {
                i += 1;
            }
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    if out.get(1) == Some(&b':') {
        out[0] = out[0].to_ascii_uppercase();
    }
    // Only ASCII bytes were removed or changed, so the bytes are still UTF-8.
    format!("{wrapper}{}", String::from_utf8_lossy(&out))
}

/// `_wp_admin_comments_scalar_query( is_array( $given ) ? $given : array() )`: the arguments of a query given in a
/// body whose values are scalars, as strings (`true` is `"1"`, `false` is `""`); an empty key is dropped. A list is an
/// array with the keys `0, 1, …`.
pub fn scalar_query(given: Option<&Value>) -> BTreeMap<String, String> {
    let entries: Vec<(String, &Value)> = match given {
        Some(Value::Map(map)) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
        Some(Value::List(items)) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v))
            .collect(),
        _ => Vec::new(),
    };
    entries
        .into_iter()
        .filter(|(k, _)| !k.is_empty())
        .filter_map(|(k, v)| scalar_string(v).map(|s| (k, s)))
        .collect()
}

/// The Plugins list query a plugin write returns to (`WP_REST_Admin_Plugins_Controller::list_query()`): the scalar
/// `plugin_status`, `paged` and `s` of `given`.
pub fn list_query(given: Option<&Value>) -> BTreeMap<String, String> {
    let mut query = scalar_query(given);
    query.retain(|k, _| matches!(k.as_str(), "plugin_status" | "paged" | "s"));
    query
}
