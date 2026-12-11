//! Plugin paths: `plugin_basename()`, `wp_register_plugin_realpath()`, `plugin_dir_path()`, `wp_normalize_path()`.

use std::path::PathBuf;

/// The stream wrappers a default PHP build registers; `wp_is_stream()` checks `stream_get_wrappers()`.
const STREAM_WRAPPERS: [&str; 12] = [
    "https",
    "ftps",
    "compress.zlib",
    "compress.bzip2",
    "php",
    "file",
    "glob",
    "data",
    "http",
    "ftp",
    "phar",
    "zip",
];

/// Port of `wp_normalize_path()`: slashes become `/`, runs collapse (a leading `//` survives),
/// a Windows drive letter is uppercased, and a stream wrapper prefix is kept untouched.
///
/// `wp_is_stream()` is done inline against PHP's default wrapper list.
pub fn normalize_path(path: &str) -> String {
    let (wrapper, rest) = match path.find("://") {
        Some(at) if STREAM_WRAPPERS.contains(&&path[..at]) => (&path[..at + 3], &path[at + 3..]),
        _ => ("", path),
    };
    let replaced = rest.replace('\\', "/");
    // preg_replace('|(?<=.)/+|', '/'): collapse runs of slashes that follow any character.
    // The first character never matches the lookbehind, so a leading run keeps its first slash
    // and collapses the rest to one more.
    let mut out = String::with_capacity(replaced.len());
    let mut run = 0usize;
    for (i, c) in replaced.chars().enumerate() {
        if c == '/' {
            run += 1;
            let limit = if i + 1 == run { 2 } else { 1 };
            if run > limit {
                continue;
            }
        } else {
            run = 0;
        }
        out.push(c);
    }
    // ':' === substr( $path, 1, 1 ): the second byte is a colon, so uppercase the first.
    if out.as_bytes().get(1) == Some(&b':') {
        let first = out.chars().next().map(|c| c.len_utf8()).unwrap_or(0);
        if first == 1 {
            out = out[..1].to_ascii_uppercase() + &out[1..];
        }
    }
    format!("{wrapper}{out}")
}

/// PHP's `dirname()` for a single level.
fn dirname(path: &str) -> String {
    if path.is_empty() {
        return String::new();
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return "/".to_string();
    }
    match trimmed.rfind('/') {
        None => ".".to_string(),
        Some(i) => {
            let head = trimmed[..i].trim_end_matches('/');
            if head.is_empty() {
                "/".to_string()
            } else {
                head.to_string()
            }
        }
    }
}

/// Port of `plugin_dir_path()`: `trailingslashit( dirname( $file ) )`.
pub fn dir_path(file: &str) -> String {
    format!("{}/", dirname(file).trim_end_matches(['/', '\\']))
}

/// The `$wp_plugin_paths` global (normalized plugin directory to its real path, in insertion order)
/// with the `WP_PLUGIN_DIR` and `WPMU_PLUGIN_DIR` constants.
#[derive(Debug, Clone)]
pub struct PluginPaths {
    plugin_dir: String,
    mu_plugin_dir: String,
    map: Vec<(String, String)>,
}

impl PluginPaths {
    /// Builds the map for the given `WP_PLUGIN_DIR` and `WPMU_PLUGIN_DIR`; both are normalized once.
    pub fn new(plugin_dir: PathBuf, mu_plugin_dir: PathBuf) -> Self {
        Self {
            plugin_dir: normalize_path(&plugin_dir.to_string_lossy()),
            mu_plugin_dir: normalize_path(&mu_plugin_dir.to_string_lossy()),
            map: Vec::new(),
        }
    }

    /// Port of `wp_register_plugin_realpath()`. `realpath` is the caller's `realpath( $file )`
    /// (`None` when it failed, so the real path becomes "." as `dirname( false )` does). Returns false when the file sits directly in
    /// the plugins or mu-plugins directory; otherwise records the directory when it differs from its real path.
    pub fn register_realpath(&mut self, file: &str, realpath: Option<&str>) -> bool {
        let plugin_path = normalize_path(&dirname(file));
        // dirname( false ) is "." when realpath() failed.
        let plugin_realpath = normalize_path(&dirname(realpath.unwrap_or("")));
        let plugin_realpath = if realpath.is_none() {
            ".".to_string()
        } else {
            plugin_realpath
        };
        if plugin_path == self.plugin_dir || plugin_path == self.mu_plugin_dir {
            return false;
        }
        if plugin_path != plugin_realpath {
            self.set(&plugin_path, &plugin_realpath);
        }
        true
    }

    /// Port of `plugin_basename()` (it sorts the map in place, as `arsort()` does): the path relative to the plugins or mu-plugins directory,
    /// with registered real paths mapped back to their symlinked directories.
    pub fn basename(&mut self, file: &str) -> String {
        let mut file = normalize_path(file);
        // arsort(): by value, descending; PHP 8 sorts are stable.
        // The sort is in place on the global, so the order persists.
        self.map.sort_by(|a, b| b.1.cmp(&a.1));
        for (dir, realdir) in &self.map {
            if file.starts_with(realdir.as_str()) {
                file = format!("{dir}{}", &file[realdir.len()..]);
            }
        }
        let stripped = file
            .strip_prefix(&format!("{}/", self.plugin_dir))
            .or_else(|| file.strip_prefix(&format!("{}/", self.mu_plugin_dir)))
            .unwrap_or(&file);
        stripped.trim_matches('/').to_string()
    }

    /// Reads `$wp_plugin_paths[ $key ]`.
    pub fn get(&self, key: &str) -> Option<String> {
        self.map
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
    }

    /// Writes `$wp_plugin_paths[ $key ] = $value`, keeping the position of an existing key.
    pub fn set(&mut self, key: &str, value: &str) {
        match self.map.iter_mut().find(|(k, _)| k == key) {
            Some(entry) => entry.1 = value.to_string(),
            None => self.map.push((key.to_string(), value.to_string())),
        }
    }

    /// Port of `unset( $wp_plugin_paths[ $key ] )`.
    pub fn remove(&mut self, key: &str) {
        self.map.retain(|(k, _)| k != key);
    }

    /// The `$wp_plugin_paths` entries in insertion order.
    pub fn entries(&self) -> Vec<(String, String)> {
        self.map.clone()
    }
}
