//! A settings screen's notices, as the reference's `prepare_notice()` gives them: a kind the admin knows, plain text,
//! and, when asked, the message's safe markup with its links into the admin made admin paths.

use speedyspec_operation_contracts::Value;
use speedyspec_wp_html_syntax::decode_attribute;

use crate::SettingsPorts;

/// The kinds a notice may have; any other is `error`.
const KINDS: [&str; 4] = ["error", "success", "warning", "info"];

/// The markup a notice keeps: `a` (`href`), `code`, `strong` and `em`.
const ALLOWED: [(&str, &[&str]); 4] = [
    ("a", &["href"]),
    ("code", &[]),
    ("strong", &[]),
    ("em", &[]),
];

/// One notice (Value Object): `kind` is its `type`; `markup` is its safe HTML, when it has some.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsNotice {
    pub kind: String,
    pub message: String,
    pub markup: Option<String>,
}

impl SettingsNotice {
    /// `{type, message, markup?}`.
    pub fn to_value(&self) -> Value {
        let mut entries = vec![
            ("type", Value::from(self.kind.as_str())),
            ("message", Value::from(self.message.as_str())),
        ];
        if let Some(markup) = &self.markup {
            entries.push(("markup", Value::from(markup.as_str())));
        }
        Value::map(entries)
    }
}

/// `prepare_notice( $message, $type, $markup )` as a value: see [`notice`].
pub fn prepare_notice(p: &SettingsPorts, message: &str, kind: &str, markup: bool) -> Value {
    notice(p, message, kind, markup).to_value()
}

/// `WP_REST_Admin_Settings_Controller::prepare_notice()`: `updated` is `success` and an unknown kind `error`; the
/// message is `wp_strip_all_tags()`'d. With `markup`, a message with an allowed tag left after `wp_kses()` also comes
/// as `markup`, its links under `admin_url()` made relative to it (`admin_url()` itself is `index.php`).
pub fn notice(p: &SettingsPorts, message: &str, kind: &str, markup: bool) -> SettingsNotice {
    let kind = if kind == "updated" { "success" } else { kind };
    let mut notice = SettingsNotice {
        kind: if KINDS.contains(&kind) { kind } else { "error" }.to_owned(),
        message: p.shell.helpers.strip_tags(message),
        markup: None,
    };
    if markup {
        let html = p.shell.helpers.kses(message, &ALLOWED);
        if html.contains('<') {
            notice.markup = Some(admin_relative_links(p, &html));
        }
    }
    notice
}

/// The `WP_HTML_Tag_Processor` loop: each `A` start tag's first `href`, decoded, that starts with `admin_url()` is
/// replaced by `href="…"` with the rest of it (`index.php` for nothing), `esc_url()`'d as `set_attribute()` writes a
/// URL attribute; an update `esc_url()` wipes out is rejected. Reads `wp_kses()` output only: markup with no
/// comments, raw text or unbalanced `<`.
fn admin_relative_links(p: &SettingsPorts, html: &str) -> String {
    let admin = p.shell.helpers.admin_url();
    let mut out = String::with_capacity(html.len());
    let mut at = 0;
    while let Some(open) = html[at..].find('<').map(|o| at + o) {
        let Some(end) = tag_end(html, open) else {
            break;
        };
        let name_end = html[open + 1..end]
            .find(|c: char| c.is_ascii_whitespace() || c == '/')
            .map_or(end, |n| open + 1 + n);
        if html[open + 1..name_end].eq_ignore_ascii_case("a")
            && let Some((start, stop, href)) = first_href(html, name_end, end)
            && let Some(relative) = href.strip_prefix(admin.as_str())
        {
            let relative = if relative.is_empty() {
                "index.php"
            } else {
                relative
            };
            let escaped = p.shell.helpers.esc_url(relative);
            if !escaped.is_empty() {
                out.push_str(&html[at..start]);
                out.push_str(&format!("href=\"{escaped}\""));
                at = stop;
            }
        }
        out.push_str(&html[at..end + 1]);
        at = end + 1;
    }
    out.push_str(&html[at..]);
    out
}

/// Where the tag opened at `open` ends (its `>`), outside quoted attribute values.
fn tag_end(html: &str, open: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in html[open..].char_indices() {
        match (quote, c) {
            (None, '"' | '\'') if in_value(html, open, i) => quote = Some(c),
            (Some(q), c) if c == q => quote = None,
            (None, '>') => return Some(open + i),
            _ => {}
        }
    }
    None
}

/// Whether a quote at `i` (from `open`) starts a value: only whitespace between it and an `=`.
fn in_value(html: &str, open: usize, i: usize) -> bool {
    html[open..open + i].trim_end().ends_with('=')
}

/// The first `href` attribute of the tag whose attributes run from `from` to its `>` at `end`, lexed as the Tag
/// Processor lexes them: its span (name to the end of its value) and its decoded value. `None` without one, or when
/// it has no value.
fn first_href(html: &str, from: usize, end: usize) -> Option<(usize, usize, String)> {
    let bytes = html.as_bytes();
    let is_space = |b: u8| matches!(b, b' ' | b'\t' | b'\x0c' | b'\r' | b'\n');
    let mut i = from;
    loop {
        while i < end && (is_space(bytes[i]) || bytes[i] == b'/') {
            i += 1;
        }
        if i >= end {
            return None;
        }
        let name_start = i;
        // A name may start with `=`; it ends at `=`, `/`, `>` or whitespace.
        i += 1;
        while i < end && !matches!(bytes[i], b'=' | b'/' | b'>') && !is_space(bytes[i]) {
            i += 1;
        }
        let name = &html[name_start..i];
        let mut j = i;
        while j < end && is_space(bytes[j]) {
            j += 1;
        }
        let mut value = None;
        if j < end && bytes[j] == b'=' {
            j += 1;
            while j < end && is_space(bytes[j]) {
                j += 1;
            }
            let value_start = j;
            if j < end && matches!(bytes[j], b'"' | b'\'') {
                let quote = bytes[j];
                j += 1;
                while j < end && bytes[j] != quote {
                    j += 1;
                }
                value = Some(&html[value_start + 1..j]);
                j = (j + 1).min(end);
            } else {
                while j < end && !is_space(bytes[j]) {
                    j += 1;
                }
                value = Some(&html[value_start..j]);
            }
            i = j;
        }
        if name.eq_ignore_ascii_case("href") {
            let value = value?;
            let decoded = String::from_utf8_lossy(&decode_attribute(value.as_bytes())).into_owned();
            return Some((name_start, i, decoded));
        }
    }
}
