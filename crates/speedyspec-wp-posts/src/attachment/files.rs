//! The path rules behind post.php's attachment file functions (7.2-RC2): what `get_attached_file()` treats as
//! relative, what `_wp_relative_upload_path()` strips, and what `wp_get_edit_root_attachment_id()` accepts.

/// `get_attached_file()`'s test for a relative `_wp_attached_file`: it neither starts with `/` nor matches
/// `|^.:\\|` (any one byte but a newline, a colon, a backslash: a Windows drive).
pub fn is_relative_path(file: &[u8]) -> bool {
    let windows = file.len() >= 3 && file[0] != b'\n' && file[1] == b':' && file[2] == b'\\';
    !file.starts_with(b"/") && !windows
}

/// `$uploads['basedir'] . "/$file"`.
pub fn join_upload_dir(basedir: &[u8], file: &[u8]) -> Vec<u8> {
    let mut path = basedir.to_vec();
    path.push(b'/');
    path.extend_from_slice(file);
    path
}

/// `_wp_relative_upload_path()` before its filter: when `path` starts with `basedir`, every occurrence of
/// `basedir` removed (`str_replace()`) and leading slashes trimmed; else `path` unchanged.
pub fn relative_upload_path(path: &[u8], basedir: &[u8]) -> Vec<u8> {
    if !path.starts_with(basedir) {
        return path.to_vec();
    }
    let replaced = if basedir.is_empty() {
        path.to_vec()
    } else {
        let mut out = Vec::with_capacity(path.len());
        let mut rest = path;
        while let Some(at) = rest.windows(basedir.len()).position(|w| w == basedir) {
            out.extend_from_slice(&rest[..at]);
            rest = &rest[at + basedir.len()..];
        }
        out.extend_from_slice(rest);
        out
    };
    let start = replaced
        .iter()
        .position(|b| *b != b'/')
        .unwrap_or(replaced.len());
    replaced[start..].to_vec()
}

/// `wp_get_edit_root_attachment_id()` from `(int) get_post_meta( $id, '_wp_attachment_edit_root_id', true )`:
/// 0 for a root below 1 or the attachment itself (a broken record, not a chain).
pub fn edit_root(root: i64, attachment_id: i64) -> i64 {
    if root <= 0 || root == attachment_id {
        0
    } else {
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths() {
        assert!(is_relative_path(b"2026/12/a.jpg"));
        assert!(is_relative_path(b"a:/b"));
        assert!(is_relative_path(b"\n:\\x"));
        assert!(!is_relative_path(b"/u/a.jpg"));
        assert!(!is_relative_path(b"C:\\u\\a.jpg"));
        assert!(!is_relative_path(b"c:\\"));
    }

    #[test]
    fn attached_file_joins_basedir() {
        assert_eq!(
            join_upload_dir(b"/u", b"2026/12/a.jpg"),
            b"/u/2026/12/a.jpg"
        );
        assert_eq!(join_upload_dir(b"", b"a.jpg"), b"/a.jpg");
    }

    #[test]
    fn relative_upload_path_strips_basedir() {
        assert_eq!(relative_upload_path(b"/u/2026/a.jpg", b"/u"), b"2026/a.jpg");
        assert_eq!(relative_upload_path(b"/u//a.jpg", b"/u"), b"a.jpg");
        assert_eq!(relative_upload_path(b"/x/a.jpg", b"/u"), b"/x/a.jpg");
        // str_replace() removes every occurrence, not only the prefix.
        assert_eq!(relative_upload_path(b"/u/b/u/a.jpg", b"/u"), b"b/a.jpg");
        // An empty basedir: str_starts_with() is true, str_replace( '', ... ) changes nothing, ltrim() runs.
        assert_eq!(relative_upload_path(b"/a.jpg", b""), b"a.jpg");
    }

    #[test]
    fn edit_root_follows_meta_chain() {
        assert_eq!(edit_root(7, 5), 7);
        assert_eq!(edit_root(0, 5), 0);
        assert_eq!(edit_root(-3, 5), 0);
        assert_eq!(edit_root(5, 5), 0);
    }
}
