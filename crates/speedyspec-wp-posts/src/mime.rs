//! `get_post_mime_types()` (post.php, 7.2-RC2 L3777-L3884) up to its `post_mime_types` filter: the six groups with
//! their labels, the document, spreadsheet and archive groups re-keyed by the MIME types their extensions map to.
//!
//! `wp_get_ext_types()` and `wp_get_mime_types()` (functions.php, with their own filters) are the caller's to pass:
//! the adapter calls them. Each extension is matched as `preg_match( '!^(' . $exts . ')$!i', $extension )` matches
//! it, with PCRE2 (the static PHP's own), byte mode.

use pcre2::bytes::RegexBuilder;
use speedyspec_php_serialize::semantics::{to_array_key, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts_contracts::{PostError, Translator};

/// One group's labels: `array( adj, noun, _n_noop( singular, plural ) )`, as WordPress lists them; `None` is no
/// context.
struct Group {
    key: &'static str,
    adj: (&'static str, Option<&'static str>),
    noun: &'static str,
    singular: &'static str,
    plural: &'static str,
}

const GROUPS: [Group; 6] = [
    Group {
        key: "image",
        adj: ("Images", None),
        noun: "Manage Images",
        singular: "Image <span class=\"count\">(%s)</span>",
        plural: "Images <span class=\"count\">(%s)</span>",
    },
    Group {
        key: "audio",
        adj: ("Audio", Some("file type group")),
        noun: "Manage Audio",
        singular: "Audio <span class=\"count\">(%s)</span>",
        plural: "Audio <span class=\"count\">(%s)</span>",
    },
    Group {
        key: "video",
        adj: ("Video", Some("file type group")),
        noun: "Manage Video",
        singular: "Video <span class=\"count\">(%s)</span>",
        plural: "Video <span class=\"count\">(%s)</span>",
    },
    Group {
        key: "document",
        adj: ("Documents", None),
        noun: "Manage Documents",
        singular: "Document <span class=\"count\">(%s)</span>",
        plural: "Documents <span class=\"count\">(%s)</span>",
    },
    Group {
        key: "spreadsheet",
        adj: ("Spreadsheets", None),
        noun: "Manage Spreadsheets",
        singular: "Spreadsheet <span class=\"count\">(%s)</span>",
        plural: "Spreadsheets <span class=\"count\">(%s)</span>",
    },
    Group {
        key: "archive",
        adj: ("Archives", Some("file type group")),
        noun: "Manage Archives",
        singular: "Archive <span class=\"count\">(%s)</span>",
        plural: "Archives <span class=\"count\">(%s)</span>",
    },
];

fn key(s: &str) -> PhpKey {
    PhpKey::Str(s.as_bytes().to_vec())
}

fn text(s: String) -> PhpValue {
    PhpValue::Str(s.into_bytes())
}

/// `_n_noop( $singular, $plural )`: the strings untranslated, no context, no domain.
fn n_noop(singular: &str, plural: &str) -> PhpValue {
    let s = || PhpValue::Str(singular.as_bytes().to_vec());
    let p = || PhpValue::Str(plural.as_bytes().to_vec());
    PhpValue::Array(vec![
        (PhpKey::Int(0), s()),
        (PhpKey::Int(1), p()),
        (key("singular"), s()),
        (key("plural"), p()),
        (key("context"), PhpValue::Null),
        (key("domain"), PhpValue::Null),
    ])
}

/// `preg_match( '!^(' . $exts . ')$!i', $extension )`; a pattern PCRE2 refuses matches nothing.
fn extension_matches(exts: &[u8], extension: &[u8]) -> bool {
    let Ok(exts) = std::str::from_utf8(exts) else {
        return false;
    };
    RegexBuilder::new()
        .caseless(true)
        .build(&format!("^({exts})$"))
        .ok()
        .and_then(|re| re.is_match(extension).ok())
        .unwrap_or(false)
}

fn entries(value: &PhpValue) -> &[(PhpKey, PhpValue)] {
    match value {
        PhpValue::Array(items) => items,
        _ => &[],
    }
}

/// `get_post_mime_types()` before `apply_filters( 'post_mime_types', … )`, over `ext_types` (`wp_get_ext_types()`)
/// and `mime_types` (`wp_get_mime_types()`).
pub fn post_mime_types(
    t: &dyn Translator,
    ext_types: &PhpValue,
    mime_types: &PhpValue,
) -> Result<PhpValue, PostError> {
    let mut out: Vec<(PhpKey, PhpValue)> = Vec::with_capacity(GROUPS.len());
    for g in &GROUPS {
        let labels = PhpValue::Array(vec![
            (PhpKey::Int(0), text(t.translate(g.adj.0, g.adj.1)?)),
            (PhpKey::Int(1), text(t.translate(g.noun, None)?)),
            (PhpKey::Int(2), n_noop(g.singular, g.plural)),
        ]);
        out.push((key(g.key), labels));
    }
    for g in GROUPS
        .iter()
        .filter(|g| !matches!(g.key, "image" | "audio" | "video"))
    {
        let group = key(g.key);
        let labels = out
            .iter()
            .find(|(k, _)| *k == group)
            .map(|(_, v)| v.clone())
            .unwrap_or(PhpValue::Null);
        let extensions = entries(ext_types)
            .iter()
            .find(|(k, _)| *k == group)
            .map(|(_, v)| v)
            .filter(|v| !matches!(v, PhpValue::Null));
        let Some(extensions) = extensions else {
            out.retain(|(k, _)| *k != group);
            continue;
        };
        let mut found: Vec<Vec<u8>> = Vec::new();
        for (_, extension) in entries(extensions) {
            let extension = to_php_string(extension);
            for (exts, mime) in entries(mime_types) {
                let exts = match exts {
                    PhpKey::Str(s) => s.clone(),
                    PhpKey::Int(i) => i.to_string().into_bytes(),
                };
                if extension_matches(&exts, &extension) {
                    let mime = to_php_string(mime);
                    if !found.contains(&mime) {
                        found.push(mime);
                    }
                    break;
                }
            }
        }
        let joined = PhpValue::Str(found.join(b",".as_slice()));
        let new_key = to_array_key(&joined).expect("a string is a key");
        match out.iter_mut().find(|(k, _)| *k == new_key) {
            Some((_, v)) => *v = labels,
            None => out.push((new_key, labels)),
        }
        out.retain(|(k, _)| *k != group);
    }
    Ok(PhpValue::Array(out))
}
