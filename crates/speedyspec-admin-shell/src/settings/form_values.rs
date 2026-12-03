//! A posted form's values as PHP reads them into `$_POST` (`php_register_variable_ex()`, the rules `parse_str()`
//! shares), and a settings error as `get_settings_errors()` gives it.

use speedyspec_admin_contracts::FormPost;
use speedyspec_wp_hooks_contracts::{HookValue, Key};

/// `max_input_nesting_level`'s default: a field nested deeper is dropped.
const MAX_INPUT_NESTING_LEVEL: usize = 64;

/// One settings error, as `get_settings_errors()` gives it: `kind` is its `type`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsError {
    pub setting: String,
    pub code: String,
    pub message: String,
    pub kind: String,
}

impl SettingsError {
    /// `array( 'setting' => …, 'code' => …, 'message' => …, 'type' => … )`, as `add_settings_error()` stores it.
    pub(crate) fn to_hook_value(&self) -> HookValue {
        HookValue::Array(vec![
            (
                Key::Str("setting".into()),
                HookValue::Str(self.setting.clone()),
            ),
            (Key::Str("code".into()), HookValue::Str(self.code.clone())),
            (
                Key::Str("message".into()),
                HookValue::Str(self.message.clone()),
            ),
            (Key::Str("type".into()), HookValue::Str(self.kind.clone())),
        ])
    }
}

/// `$_POST` of `post`'s fields, unslashed: each name as PHP registers it (leading spaces dropped, `.` and ` ` in the
/// base name made `_`, `a[b][]` nested, an unclosed first `[` kept as `_` and text, a field nested deeper than 64
/// levels dropped), each value a string; a later field replaces an earlier one in its place.
pub fn form_values(post: &FormPost) -> Vec<(String, HookValue)> {
    let mut values = Vec::new();
    for (name, value) in &post.fields {
        register_variable(&mut values, name, HookValue::Str(value.clone()));
    }
    values
        .into_iter()
        .map(|(key, value)| (key_text(&key), value))
        .collect()
}

/// `name`'s value in `values` (`$values[ $name ]`).
pub(crate) fn value_of<'a>(values: &'a [(String, HookValue)], name: &str) -> Option<&'a HookValue> {
    values.iter().find(|(key, _)| key == name).map(|(_, v)| v)
}

/// One field into `into`, as `php_register_variable_ex()` registers it.
fn register_variable(into: &mut Vec<(Key, HookValue)>, name: &str, value: HookValue) {
    let name = name.trim_start_matches(' ');
    let open = name.find('[');
    let mut base: String = name[..open.unwrap_or(name.len())]
        .chars()
        .map(|c| if c == ' ' || c == '.' { '_' } else { c })
        .collect();
    let mut indexes: Vec<Option<String>> = Vec::new();
    if let Some(open) = open {
        let mut at = open;
        loop {
            let rest = &name[at + 1..];
            let Some(close) = rest.find(']') else {
                if indexes.is_empty() {
                    // Not an index: the `[` and what follows belong to the name.
                    base.push('_');
                    base.push_str(rest);
                }
                break;
            };
            let index = &rest[..close];
            indexes.push((!index.is_empty()).then(|| index.to_owned()));
            at += close + 2;
            if name.as_bytes().get(at) != Some(&b'[') {
                break;
            }
        }
    }
    if base.is_empty() || indexes.len() > MAX_INPUT_NESTING_LEVEL {
        return;
    }
    let keys: Vec<Option<Key>> = indexes.iter().map(|i| i.as_deref().map(key_of)).collect();
    place(into, Some(key_of(&base)), &keys, value);
}

/// `value` at `key` (`None`: appended), then deeper along `rest`, each level made an array where it is not one.
fn place(
    slot: &mut Vec<(Key, HookValue)>,
    key: Option<Key>,
    rest: &[Option<Key>],
    value: HookValue,
) {
    let Some((next, deeper)) = rest.split_first() else {
        match key {
            Some(key) => set(slot, key, value),
            None => push(slot, value),
        }
        return;
    };
    let key = match key {
        Some(key) => key,
        None => {
            push(slot, HookValue::Array(Vec::new()));
            slot.last().map_or(Key::Int(0), |(k, _)| k.clone())
        }
    };
    if !matches!(get(slot, &key), Some(HookValue::Array(_))) {
        set(slot, key.clone(), HookValue::Array(Vec::new()));
    }
    if let Some((_, HookValue::Array(inner))) = slot.iter_mut().find(|(k, _)| *k == key) {
        place(inner, next.clone(), deeper, value);
    }
}

fn get<'a>(items: &'a [(Key, HookValue)], key: &Key) -> Option<&'a HookValue> {
    items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// `$array[ $key ] = $value`: in the key's place when it is there.
fn set(items: &mut Vec<(Key, HookValue)>, key: Key, value: HookValue) {
    match items.iter_mut().find(|(k, _)| *k == key) {
        Some((_, slot)) => *slot = value,
        None => items.push((key, value)),
    }
}

/// `$array[] = $value`: the next integer key after the largest one (0 for none).
fn push(items: &mut Vec<(Key, HookValue)>, value: HookValue) {
    let next = items
        .iter()
        .filter_map(|(k, _)| match k {
            Key::Int(i) => Some(*i),
            Key::Str(_) => None,
        })
        .max()
        .map_or(0, |max| max.saturating_add(1).max(0));
    items.push((Key::Int(next), value));
}

/// An array key as PHP makes it from a string: a canonical decimal integer is an integer key.
fn key_of(s: &str) -> Key {
    let canonical = s == "0"
        || (!s.is_empty() && {
            let digits = s.strip_prefix('-').unwrap_or(s);
            !digits.is_empty()
                && !digits.starts_with('0')
                && digits.bytes().all(|b| b.is_ascii_digit())
        });
    match canonical.then(|| s.parse::<i64>().ok()).flatten() {
        Some(i) => Key::Int(i),
        None => Key::Str(s.to_owned()),
    }
}

fn key_text(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}

/// The pairs of an `application/x-www-form-urlencoded` body, decoded as PHP decodes them (`+` is a space).
pub(crate) fn parse_form(body: &[u8]) -> Vec<(String, String)> {
    body.split(|b| *b == b'&')
        .filter(|segment| !segment.is_empty())
        .map(|segment| {
            let (name, value) = match segment.iter().position(|b| *b == b'=') {
                Some(at) => (&segment[..at], &segment[at + 1..]),
                None => (segment, &b""[..]),
            };
            (url_decode(name), url_decode(value))
        })
        .collect()
}

/// PHP's `urldecode()`: `+` as a space, `%XX` decoded.
fn url_decode(bytes: &[u8]) -> String {
    let hex = |b: u8| (b as char).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let pair = (
            bytes.get(i + 1).copied().and_then(hex),
            bytes.get(i + 2).copied().and_then(hex),
        );
        match (bytes[i], pair) {
            (b'+', _) => out.push(b' '),
            (b'%', (Some(hi), Some(lo))) => {
                out.push((hi * 16 + lo) as u8);
                i += 2;
            }
            (b, _) => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_as_urldecode() {
        assert_eq!(
            parse_form(b"a=1&b%5B%5D=x+y&c&&d=%zz"),
            [
                ("a".to_owned(), "1".to_owned()),
                ("b[]".to_owned(), "x y".to_owned()),
                ("c".to_owned(), String::new()),
                ("d".to_owned(), "%zz".to_owned()),
            ]
        );
    }
}
