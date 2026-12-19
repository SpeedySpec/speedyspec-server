//! The text domain loading functions' decisions as plain functions over strings: which files `load_textdomain()`
//! tries, which file just-in-time loading asks for, which files `get_available_languages()` and
//! `wp_get_installed_translations()` count, and how a PO header value is cleaned.
//!
//! The binding runs the effects (hooks, the controller, the registry, the file system) around them, in WordPress's
//! order. Every string operation here is byte-for-byte PHP's (`substr_replace()` with a negative start,
//! `basename()` with a suffix, `str_starts_with()`, and `preg_match()` without the `u` flag).

/// PHP's `substr_replace( $s, $with, -$n )`: the last `n` bytes (all of them when shorter) replaced.
fn replace_tail(s: &str, n: usize, with: &str) -> String {
    let bytes = s.as_bytes();
    let keep = bytes.len().saturating_sub(n);
    let mut out = bytes[..keep].to_vec();
    out.extend_from_slice(with.as_bytes());
    String::from_utf8(out).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

/// PHP's `basename( $path, $suffix )` for `/`-separated paths: the last component (trailing slashes ignored), with
/// `suffix` removed when the component ends with it and is longer than it.
pub fn basename<'a>(path: &'a str, suffix: &str) -> &'a str {
    let trimmed = path.trim_end_matches('/');
    let name = match trimmed.rfind('/') {
        Some(i) => &trimmed[i + 1..],
        None => trimmed,
    };
    match name.strip_suffix(suffix) {
        Some(stem) if !suffix.is_empty() && !stem.is_empty() => stem,
        _ => name,
    }
}

/// `load_textdomain()`'s files for `$mofile`, in the order tried: the `.l10n.{format}` file first unless the
/// preferred format is `mo`, then `$mofile` itself. A format other than `php` or `mo` is `php`.
pub fn translation_candidates(mofile: &str, format: &str) -> Vec<String> {
    let format = if format == "mo" { "mo" } else { "php" };
    let mut files = Vec::with_capacity(2);
    if format != "mo" {
        files.push(replace_tail(
            mofile,
            ".mo".len(),
            &format!(".l10n.{format}"),
        ));
    }
    files.push(mofile.to_owned());
    files
}

/// `_load_textdomain_just_in_time()`'s file: `{$path}{$locale}.mo` when `path` is under the template or stylesheet
/// directory (each given with its trailing slash), else `{$path}{$domain}-{$locale}.mo`.
pub fn jit_mofile(
    path: &str,
    domain: &str,
    locale: &str,
    template_dir: &str,
    stylesheet_dir: &str,
) -> String {
    if path.starts_with(template_dir) || path.starts_with(stylesheet_dir) {
        format!("{path}{locale}.mo")
    } else {
        format!("{path}{domain}-{locale}.mo")
    }
}

/// `get_available_languages()`'s language code for a file: its name without `.mo` or `.l10n.php`; none for the
/// `continents-cities*`, `ms-*` and `admin-*` files.
pub fn available_language(file: &str) -> Option<String> {
    let name = basename(basename(file, ".mo"), ".l10n.php");
    let skipped = ["continents-cities", "ms-", "admin-"]
        .iter()
        .any(|prefix| name.starts_with(prefix));
    (!skipped).then(|| name.to_owned())
}

/// Where `\.(?:mo|l10n\.php)` matches at `at`.
fn extension_at(s: &[u8], at: usize) -> bool {
    let rest = &s[at.min(s.len())..];
    rest.starts_with(b".mo") || rest.starts_with(b".l10n.php")
}

/// The end of `[a-z]{2,3}(?:_[A-Z]{2})?(?:_[a-z0-9]+)?` followed by the extension, starting at `at`, in PCRE's order
/// of preference (greedy quantifiers, backtracking).
fn locale_at(s: &[u8], at: usize) -> Option<usize> {
    let lower = |i: usize| s.get(i).is_some_and(u8::is_ascii_lowercase);
    for letters in [3, 2] {
        if !(at..at + letters).all(lower) {
            continue;
        }
        let after_letters = at + letters;
        let region = (s.get(after_letters) == Some(&b'_')
            && (after_letters + 1..after_letters + 3)
                .all(|i| s.get(i).is_some_and(u8::is_ascii_uppercase)))
        .then_some(after_letters + 3);
        for after_region in region.into_iter().chain([after_letters]) {
            let mut variants = Vec::new();
            if s.get(after_region) == Some(&b'_') {
                let mut end = after_region + 1;
                while s
                    .get(end)
                    .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                {
                    end += 1;
                }
                variants.extend((after_region + 2..=end).rev());
            }
            variants.push(after_region);
            if let Some(end) = variants.into_iter().find(|&end| extension_at(s, end)) {
                return Some(end);
            }
        }
    }
    None
}

/// `wp_get_installed_translations()`'s text domain and language for a file: RC2's
/// `/(?:(.+)-)?([a-z]{2,3}(?:_[A-Z]{2})?(?:_[a-z0-9]+)?)\.(?:mo|l10n\.php)/` over `basename( $file )`, with an empty
/// text domain read as `default`.
pub fn installed_translation(file: &str) -> Option<(String, String)> {
    let s = basename(file, "").as_bytes();
    let text = |range: std::ops::Range<usize>| String::from_utf8_lossy(&s[range]).into_owned();
    for start in 0..s.len() {
        // `(.+)-`: the longest run first (`.` stops at a newline), at least one byte.
        let run_end = s[start..]
            .iter()
            .position(|&b| b == b'\n')
            .map_or(s.len(), |i| start + i);
        for dash in (start + 1..run_end).rev() {
            if s[dash] != b'-' {
                continue;
            }
            if let Some(end) = locale_at(s, dash + 1) {
                return Some((text(start..dash), text(dash + 1..end)));
            }
        }
        if let Some(end) = locale_at(s, start) {
            return Some(("default".to_owned(), text(start..end)));
        }
    }
    None
}

/// `wp_get_pomo_file_data()`'s value for a header read from a PO file: a closing `"` dropped, and with it the
/// literal `\n` before it.
pub fn pomo_header_value(raw: &str) -> String {
    match raw.strip_suffix('"') {
        Some(value) => value.strip_suffix("\\n").unwrap_or(value).to_owned(),
        None => raw.to_owned(),
    }
}
