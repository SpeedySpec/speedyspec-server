//! The `user-queries` cache (class-wp-user-query.php L1053-L1104) and the salted-cache helpers it reaches
//! (cache-compat.php L214-L257, functions.php's `wp_cache_get_last_changed()`), copied rather than shared.

use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookName, HookValue, Key};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_users_contracts::UserError;

use super::UserQueryPorts;
use super::vars::{isset, var};
use crate::caches::cache_error;
use crate::php::{hook_error, hs, hv, pv};

/// `md5( $text )` as lower-case hex.
pub(crate) fn md5_hex(text: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    let k: Vec<u32> = (0..64)
        .map(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
        .collect();
    let mut message = text.to_vec();
    let bits = (text.len() as u64).wrapping_mul(8);
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bits.to_le_bytes());
    let (mut a0, mut b0, mut c0, mut d0) = (
        0x6745_2301u32,
        0xefcd_ab89u32,
        0x98ba_dcfeu32,
        0x1032_5476u32,
    );
    for chunk in message.chunks(64) {
        let m: Vec<u32> = chunk
            .chunks(4)
            .map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]]))
            .collect();
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let rotated = a
                .wrapping_add(f)
                .wrapping_add(k[i])
                .wrapping_add(m[g])
                .rotate_left(S[i]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(rotated);
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }
    [a0, b0, c0, d0]
        .iter()
        .flat_map(|w| w.to_le_bytes())
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `generate_cache_key()`'s body (L1053-L1062): `get_users:` and the md5 of the statement with wpdb's placeholder
/// escape removed. The query vars are not part of it.
pub(crate) fn cache_key(sql: &[u8], ports: &UserQueryPorts) -> Result<Vec<u8>, UserError> {
    let sql = ports.sql.remove_placeholder_escape(sql)?;
    Ok(format!("get_users:{}", md5_hex(&sql)).into_bytes())
}

fn group(name: &str) -> HookValue {
    HookValue::Str(name.into())
}

/// `wp_cache_get_last_changed( $group )`: the stored value, or `wp_cache_set_last_changed()`'s new one (which fires
/// `wp_cache_set_last_changed`).
pub fn last_changed(name: &str, ports: &UserQueryPorts) -> Result<PhpValue, UserError> {
    let key = HookValue::Str("last_changed".into());
    let stored = ports
        .cache
        .get(&key, &group(name), false)
        .map_err(cache_error)?;
    if let Some(value) = &stored
        && !is_empty(&pv(value).unwrap_or(PhpValue::Bool(true)))
    {
        return Ok(pv(value).unwrap_or(PhpValue::Null));
    }
    let previous = stored.unwrap_or(HookValue::Bool(false));
    let time = PhpValue::Str(ports.clock.microtime()?);
    ports
        .cache
        .set(&key, hv(&time), &group(name), 0)
        .map_err(cache_error)?;
    ports
        .hooks
        .do_action(
            &HookName::from("wp_cache_set_last_changed"),
            vec![group(name), hv(&time), previous],
        )
        .map_err(hook_error)?;
    Ok(time)
}

/// The salt as `wp_cache_*_salted()` compares it: an array joined with `:`.
fn salt_text(salt: &PhpValue) -> PhpValue {
    match salt {
        PhpValue::Array(items) => PhpValue::Str(
            items
                .iter()
                .map(|(_, v)| to_php_string(v))
                .collect::<Vec<_>>()
                .join(b":".as_slice()),
        ),
        other => other.clone(),
    }
}

/// `wp_cache_get_salted( $key, $group, $salt )`: the stored `data` when the entry is an array whose `salt` is the
/// salt, strictly; else `None`.
pub fn get_salted(
    cache: &dyn ObjectCache,
    key: &PhpValue,
    name: &str,
    salt: &PhpValue,
) -> Result<Option<HookValue>, UserError> {
    let salt = salt_text(salt);
    let Some(entry) = cache
        .get(&hv(key), &group(name), false)
        .map_err(cache_error)?
    else {
        return Ok(None);
    };
    let HookValue::Array(items) = &entry else {
        return Ok(None);
    };
    let find = |name: &str| {
        items
            .iter()
            .find(|(k, _)| matches!(k, Key::Str(s) if s == name))
            .map(|(_, v)| v)
    };
    let (Some(stored_salt), Some(data)) = (find("salt"), find("data")) else {
        return Ok(None);
    };
    if matches!(stored_salt, HookValue::Null) || matches!(data, HookValue::Null) {
        return Ok(None);
    }
    if pv(stored_salt).as_ref() != Some(&salt) {
        return Ok(None);
    }
    Ok(Some(data.clone()))
}

/// `wp_cache_set_salted( $key, $data, $group, $salt, $expire )`: `array( 'data' => $data, 'salt' => $salt )`.
pub fn set_salted(
    cache: &dyn ObjectCache,
    key: &PhpValue,
    data: HookValue,
    name: &str,
    salt: &PhpValue,
    expire: i64,
) -> Result<bool, UserError> {
    let entry = HookValue::Array(vec![
        (Key::Str("data".into()), data),
        (Key::Str("salt".into()), hv(&salt_text(salt))),
    ]);
    cache
        .set(&hv(key), entry, &group(name), expire)
        .map_err(cache_error)
}

/// `get_cache_last_changed( $args )`'s body (L1072-L1104): the `users` value, plus the `posts` one, read on
/// `blog_id`'s site, when `has_published_posts` is truthy or `orderby` names `post_count`.
pub(crate) fn last_changed_salt(
    qv: &PhpValue,
    ports: &UserQueryPorts,
) -> Result<PhpValue, UserError> {
    let mut salts = vec![(PhpKey::Int(0), last_changed("users", ports)?)];
    let orderby = var(qv, "orderby");
    let ordersby: Vec<PhpValue> = if is_empty(orderby) {
        vec![PhpValue::Str(Vec::new())]
    } else if let PhpValue::Array(items) = orderby {
        items.iter().map(|(_, v)| v.clone()).collect()
    } else {
        to_php_string(orderby)
            .split(|b| matches!(b, b',' | b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c'))
            .map(|p| PhpValue::Str(p.to_vec()))
            .collect()
    };
    let blog_id = if isset(qv, "blog_id") {
        speedyspec_php_serialize::semantics::to_php_int(var(qv, "blog_id")).unsigned_abs()
    } else {
        0
    };
    let post_count = ordersby
        .iter()
        .any(|o| matches!(o, PhpValue::Str(s) if s == b"post_count"));
    if !is_empty(var(qv, "has_published_posts")) || post_count {
        let switch = blog_id != 0 && ports.sites.current_blog_id()? != blog_id;
        if switch {
            ports.sites.switch_to_blog(&PhpValue::Int(blog_id as i64))?;
        }
        let posts = last_changed("posts", ports);
        if switch {
            ports.sites.restore_current_blog()?;
        }
        salts.push((PhpKey::Int(1), posts?));
    }
    let _ = hs;
    Ok(PhpValue::Array(salts))
}
