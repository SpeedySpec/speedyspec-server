//! The path and URL rules behind post.php's attachment URL, type and icon functions (7.2-RC2): PHP's `dirname()`,
//! `wp_basename()`, `trailingslashit()`, `_wp_get_attachment_relative_path()` (media.php), the extension
//! `wp_mime_type_icon()` cuts from a file, and the icon name it keys an icon by.

/// PHP's `dirname( $path )` on a Unix build: `.` for a path with no slash, `/` for the root, else everything before
/// the last slash, trailing slashes trimmed first.
pub fn php_dirname(path: &[u8]) -> Vec<u8> {
    if path.is_empty() {
        return Vec::new();
    }
    let end = match path.iter().rposition(|b| *b != b'/') {
        Some(e) => e + 1,
        None => return b"/".to_vec(),
    };
    let trimmed = &path[..end];
    let Some(slash) = trimmed.iter().rposition(|b| *b == b'/') else {
        return b".".to_vec();
    };
    let head = &trimmed[..slash];
    match head.iter().rposition(|b| *b != b'/') {
        Some(e) => head[..=e].to_vec(),
        None => b"/".to_vec(),
    }
}

/// `wp_basename( $path )`: the last component, `/` and `\` both separators, trailing separators ignored.
pub fn wp_basename(path: &[u8]) -> Vec<u8> {
    let sep = |b: &u8| *b == b'/' || *b == b'\\';
    let end = match path.iter().rposition(|b| !sep(b)) {
        Some(e) => e + 1,
        None => return Vec::new(),
    };
    let trimmed = &path[..end];
    let start = trimmed.iter().rposition(sep).map_or(0, |s| s + 1);
    trimmed[start..].to_vec()
}

/// `trailingslashit( $value )`.
pub fn trailingslashit(value: &[u8]) -> Vec<u8> {
    let end = value
        .iter()
        .rposition(|b| *b != b'/' && *b != b'\\')
        .map_or(0, |e| e + 1);
    let mut out = value[..end].to_vec();
    out.push(b'/');
    out
}

/// `_wp_get_attachment_relative_path( $file )` (media.php): the file's directory, relative to `wp-content/uploads`
/// when it has one; `''` for a bare file name.
pub fn attachment_relative_path(file: &[u8]) -> Vec<u8> {
    let dirname = php_dirname(file);
    if dirname == b"." {
        return Vec::new();
    }
    const UPLOADS: &[u8] = b"wp-content/uploads";
    match dirname.windows(UPLOADS.len()).position(|w| w == UPLOADS) {
        Some(at) => {
            let rest = &dirname[at + UPLOADS.len()..];
            let start = rest.iter().position(|b| *b != b'/').unwrap_or(rest.len());
            rest[start..].to_vec()
        }
        None => dirname,
    }
}

/// `str_replace( $search, $replace, $subject )` for one search string; an empty search changes nothing.
pub fn replace_all(subject: &[u8], search: &[u8], replace: &[u8]) -> Vec<u8> {
    if search.is_empty() {
        return subject.to_vec();
    }
    let mut out = Vec::with_capacity(subject.len());
    let mut rest = subject;
    while let Some(at) = rest.windows(search.len()).position(|w| w == search) {
        out.extend_from_slice(&rest[..at]);
        out.extend_from_slice(replace);
        rest = &rest[at + search.len()..];
    }
    out.extend_from_slice(rest);
    out
}

/// `preg_replace( '/^.+?\.([^.]+)$/', '$1', $file )`: the text after the last dot, when one at least one byte in
/// (with no newline before it) is followed by text with no dot; else the file unchanged.
pub fn icon_extension(file: &[u8]) -> Vec<u8> {
    let Some(dot) = file.iter().rposition(|b| *b == b'.') else {
        return file.to_vec();
    };
    let after = &file[dot + 1..];
    if dot == 0 || after.is_empty() || file[..dot].contains(&b'\n') {
        return file.to_vec();
    }
    after.to_vec()
}

/// `preg_replace( '/^([^.]*).*$/', '$1', wp_basename( $file ) )`: an icon file's name up to its first dot.
pub fn icon_name(file: &[u8]) -> Vec<u8> {
    let base = wp_basename(file);
    let end = base.iter().position(|b| *b == b'.').unwrap_or(base.len());
    base[..end].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirname_matches_php() {
        for (path, dir) in [
            (&b"/u/2026/a.jpg"[..], &b"/u/2026"[..]),
            (b"a.jpg", b"."),
            (b"/a.jpg", b"/"),
            (b"/", b"/"),
            (b"", b""),
            (b"a/b/", b"a"),
            (b"a//b", b"a"),
            (b"http://example.org/x/y.jpg", b"http://example.org/x"),
        ] {
            assert_eq!(php_dirname(path), dir, "{}", String::from_utf8_lossy(path));
        }
    }

    #[test]
    fn basename_matches_wp_basename() {
        assert_eq!(wp_basename(b"/u/2026/a.jpg"), b"a.jpg");
        assert_eq!(wp_basename(b"C:\\u\\a.jpg"), b"a.jpg");
        assert_eq!(wp_basename(b"a/b/"), b"b");
        assert_eq!(wp_basename(b"/"), b"");
    }

    #[test]
    fn relative_path_under_uploads() {
        assert_eq!(attachment_relative_path(b"a.jpg"), b"");
        assert_eq!(
            attachment_relative_path(b"/srv/wp-content/uploads/2007/06/a.jpg"),
            b"2007/06"
        );
        assert_eq!(attachment_relative_path(b"/srv/other/a.jpg"), b"/srv/other");
        assert_eq!(
            attachment_relative_path(b"/srv/wp-content/uploads/a.jpg"),
            b""
        );
    }

    #[test]
    fn icon_extension_is_the_last_dot_segment() {
        assert_eq!(icon_extension(b"/u/a.b.jpg"), b"jpg");
        assert_eq!(icon_extension(b"noext"), b"noext");
        assert_eq!(icon_extension(b".htaccess"), b".htaccess");
        assert_eq!(icon_extension(b"a."), b"a.");
        assert_eq!(icon_extension(b""), b"");
    }

    #[test]
    fn icon_name_is_up_to_the_first_dot() {
        assert_eq!(icon_name(b"/w/images/media/video.svg"), b"video");
        assert_eq!(
            icon_name(b"/w/images/media/spreadsheet.min.png"),
            b"spreadsheet"
        );
    }

    #[test]
    fn replace_all_is_str_replace() {
        assert_eq!(
            replace_all(b"/u/a/u", b"/u", b"http://x"),
            b"http://x/ahttp://x"
        );
        assert_eq!(replace_all(b"abc", b"", b"z"), b"abc");
    }
}
