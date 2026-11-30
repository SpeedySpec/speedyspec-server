//! [`PhpObjectCache`]'s fallback while `wp_cache_get()` is undeclared: a miss for every read and no write, as the
//! contract's neutral answers. A SpeedySpec worker never reaches it, since the object cache area declares the
//! `wp_cache_*()` functions at the start of every request; this binary boots without them, so the adapter is called
//! directly in a request that has none. Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database
//! `<database>_query_cache_undeclared`), for the `wpdb` area the boot configures.

mod support;

use speedyspec_php_ext::{Key, Value};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_query_php::PhpObjectCache;

fn main() {
    let Some(url) = support::mysql("query_cache_undeclared") else {
        return;
    };
    let booted = support::boot_without_cache_functions(&url);
    let php = &booted.php;
    php.restart_request().unwrap();
    let mut failures = 0;
    let declared = php.eval(
        "speedyspec://query/case",
        "return function_exists('wp_cache_get') || function_exists('wp_cache_set');",
    );
    support::check(
        &mut failures,
        "no_wp_cache_function_is_declared",
        matches!(declared, Ok(Value::Bool(false))),
        &declared,
    );

    let cache = PhpObjectCache;
    let (key, group) = (Value::Str("k".into()), Value::Str("post-queries".into()));
    let data = Value::Int(1);
    let keys = [Value::Str("a".into()), Value::Int(2)];
    let pairs = vec![
        (Key::Str("a".into()), Value::Int(1)),
        (Key::Int(2), Value::Int(2)),
    ];
    let misses = vec![(Key::Str("a".into()), false), (Key::Int(2), false)];
    let mut read = None;
    let read_with = cache.read_with(&key, &group, false, &mut |v| read = Some(v.cloned()));
    let cases: [(&str, bool, String); 12] = [
        (
            "get",
            matches!(cache.get(&key, &group, false), Ok(None)),
            String::new(),
        ),
        (
            "read_with",
            matches!(read_with, Ok(())) && matches!(read, Some(None)),
            format!("{read:?}"),
        ),
        (
            "get_multiple",
            matches!(cache.get_multiple(&keys, &group, false), Ok(found)
                if found == vec![(Key::Str("a".into()), Value::Bool(false)), (Key::Int(2), Value::Bool(false))]),
            String::new(),
        ),
        ("peek", cache.peek(&key, &group).is_none(), String::new()),
        (
            "add",
            matches!(cache.add(&key, data.clone(), &group, 0), Ok(false)),
            String::new(),
        ),
        (
            "add_multiple",
            matches!(cache.add_multiple(pairs.clone(), &group, 0), Ok(flags) if flags == misses),
            String::new(),
        ),
        (
            "set",
            matches!(cache.set(&key, data, &group, 0), Ok(false)),
            String::new(),
        ),
        (
            "set_multiple",
            matches!(cache.set_multiple(pairs, &group, 0), Ok(flags) if flags == misses),
            String::new(),
        ),
        (
            "delete",
            matches!(cache.delete(&key, &group), Ok(false)),
            String::new(),
        ),
        (
            "delete_multiple",
            matches!(cache.delete_multiple(&keys, &group), Ok(flags) if flags.is_empty()),
            String::new(),
        ),
        ("is_persistent", !cache.is_persistent(), String::new()),
        // No function to call, so nothing is raised either.
        (
            "add_global_groups",
            {
                cache.add_global_groups(std::slice::from_ref(&group));
                true
            },
            String::new(),
        ),
    ];
    for (name, ok, detail) in cases {
        support::check(
            &mut failures,
            &format!("undeclared: ObjectCache::{name}"),
            ok,
            detail,
        );
    }
    let after = php.eval(
        "speedyspec://query/case",
        "return function_exists('wp_cache_get');",
    );
    support::check(
        &mut failures,
        "still_undeclared_after",
        matches!(after, Ok(Value::Bool(false))),
        &after,
    );
    if failures > 0 {
        std::process::exit(1);
    }
}
