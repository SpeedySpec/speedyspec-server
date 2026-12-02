//! Site membership's pure steps: `get_blogs_of_user()` (user.php L1060-L1158), `is_user_member_of_blog()`'s key
//! (L1217-L1221), `remove_user_from_blog()`'s new primary site (ms-functions.php L266-L276) and `is_user_spammy()`.

use speedyspec_php_serialize::semantics::{to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_users_contracts::SiteFacts;

use crate::php::numeric_string;

/// `str_replace( $search, '', $subject )` for one search string.
fn remove_all(subject: &[u8], search: &[u8]) -> Vec<u8> {
    if search.is_empty() {
        return subject.to_vec();
    }
    let mut out = Vec::with_capacity(subject.len());
    let mut i = 0;
    while i < subject.len() {
        if subject[i..].starts_with(search) {
            i += search.len();
        } else {
            out.push(subject[i]);
            i += 1;
        }
    }
    out
}

/// The site ids a user's meta keys name (L1102-L1122): blog 1's `{base_prefix}capabilities` first, but only when
/// `MULTISITE` is defined; then each other key ending in `capabilities` and starting with the base prefix, with
/// every occurrence of the prefix and of `_capabilities` removed, when what is left `is_numeric()` (cast with
/// `(int)`).
pub fn capability_site_ids(
    keys: &[PhpKey],
    base_prefix: &[u8],
    multisite_defined: bool,
) -> Vec<i64> {
    let name = |k: &PhpKey| match k {
        PhpKey::Str(s) => s.clone(),
        PhpKey::Int(i) => i.to_string().into_bytes(),
    };
    let blog_one = [base_prefix, b"capabilities"].concat();
    let mut ids = Vec::new();
    let mut rest: Vec<Vec<u8>> = keys.iter().map(name).collect();
    if multisite_defined && rest.contains(&blog_one) {
        ids.push(1);
        rest.retain(|k| *k != blog_one);
    }
    for key in rest {
        if !key.ends_with(b"capabilities") {
            continue;
        }
        if !base_prefix.is_empty() && !key.starts_with(base_prefix) {
            continue;
        }
        let site = remove_all(&remove_all(&key, base_prefix), b"_capabilities");
        if !numeric_string(&site) {
            continue;
        }
        ids.push(to_php_int(&PhpValue::Str(site)));
    }
    ids
}

fn object(fields: Vec<(&str, PhpValue)>) -> PhpValue {
    PhpValue::Object {
        class: "stdClass".into(),
        properties: fields
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    }
}

/// The single-site answer (L1086-L1096): the current site as `userblog_id`, `blogname`, empty `domain` and `path`,
/// `site_id` 1, `siteurl`, and `0` for `archived`, `spam` and `deleted`, keyed by the site id.
pub fn single_site_blogs(site_id: i64, blogname: PhpValue, siteurl: PhpValue) -> PhpValue {
    let empty = || PhpValue::Str(Vec::new());
    PhpValue::Array(vec![(
        PhpKey::Int(site_id),
        object(vec![
            ("userblog_id", PhpValue::Int(site_id)),
            ("blogname", blogname),
            ("domain", empty()),
            ("path", empty()),
            ("site_id", PhpValue::Int(1)),
            ("siteurl", siteurl),
            ("archived", PhpValue::Int(0)),
            ("spam", PhpValue::Int(0)),
            ("deleted", PhpValue::Int(0)),
        ]),
    )])
}

/// The multisite answer (L1139-L1152): each site `get_sites()` found, keyed by id.
pub fn site_entries(sites: &[SiteFacts]) -> PhpValue {
    let mut out: Vec<(PhpKey, PhpValue)> = Vec::new();
    for site in sites {
        let entry = object(vec![
            ("userblog_id", PhpValue::Int(site.id)),
            ("blogname", site.blogname.clone()),
            ("domain", site.domain.clone()),
            ("path", site.path.clone()),
            ("site_id", site.network_id.clone()),
            ("siteurl", site.siteurl.clone()),
            ("archived", site.archived.clone()),
            ("mature", site.mature.clone()),
            ("spam", site.spam.clone()),
            ("deleted", site.deleted.clone()),
        ]);
        let key = PhpKey::Int(site.id);
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = entry,
            None => out.push((key, entry)),
        }
    }
    PhpValue::Array(out)
}

/// The meta key `is_user_member_of_blog()` reads (L1217-L1221): `{base_prefix}capabilities` only when `$blog_id` is
/// the int 1 (`1 === $blog_id`), `{base_prefix}{$blog_id}_capabilities` otherwise.
pub fn member_key(base_prefix: &[u8], blog_id: &PhpValue) -> Vec<u8> {
    if matches!(blog_id, PhpValue::Int(1)) {
        return [base_prefix, b"capabilities"].concat();
    }
    [base_prefix, &to_php_string(blog_id), b"_capabilities"].concat()
}

/// `remove_user_from_blog()`'s new primary site (L266-L276): the first of the user's sites other than `blog_id`,
/// as its id and domain, or `''` and `''` when there is none.
pub fn new_primary(blogs: &PhpValue, blog_id: i64) -> (PhpValue, PhpValue) {
    let field = |site: &PhpValue, name: &str| match site {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .find(|(k, _)| matches!(k, PhpKey::Str(s) if s == name.as_bytes()))
            .map(|(_, v)| v.clone()),
        _ => None,
    };
    if let PhpValue::Array(items) = blogs {
        for (_, site) in items {
            let id = field(site, "userblog_id").unwrap_or(PhpValue::Null);
            if matches!(id, PhpValue::Int(i) if i == blog_id) {
                continue;
            }
            return (id, field(site, "domain").unwrap_or(PhpValue::Null));
        }
    }
    (PhpValue::Str(Vec::new()), PhpValue::Str(Vec::new()))
}

/// `isset( $user->spam ) && '1' === $user->spam`: a string `'1'` only.
pub fn is_spammy(spam: Option<&PhpValue>) -> bool {
    matches!(spam, Some(PhpValue::Str(s)) if s == b"1")
}
