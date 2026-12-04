//! Replays `compat/users-read`'s reading, cache and sanitizing scenarios (single site and multisite) through the read
//! rules in Rust, and compares each step's answer and the fixture users' cache entries with WordPress 7.2-RC2's.
//!
//! Each scenario starts from the fixture with nothing cached. The steps that need PHP (`WP_User`'s methods) are where
//! a scenario stops; the PHP replay in `speedyspec-wp-users-php` covers them. `new WP_User( $id )` is emulated as
//! WordPress runs it for an existing user: `get_data_by( 'id', $id )`, then `get_user_meta( $id, 'wp_capabilities',
//! true )` through `for_site()`. The named callbacks the scenarios add are Rust callbacks that do what theirs do.

#[path = "read/query.rs"]
mod query;
mod support;

use serde_json::{Value as Json, json};
use speedyspec_php_serialize::{PhpValue, from_hook_value};
use speedyspec_wp_hooks_contracts::{Callback, CallbackId, HookApi, HookName, HookValue};
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, Metadata, ObjectId};
use speedyspec_wp_users::{
    UserCacheKeys, cache_users, clean_user_cache, get_data_by, sanitize_user_field,
    set_users_last_changed, update_user_caches,
};
use speedyspec_wp_users_contracts::UserError;
use support::{Fixture, Rig, field, php, plain, plain_hook};

/// The scenarios this replay runs.
const SCENARIOS: [&str; 8] = [
    "data_by_fields",
    "data_by_ids",
    "data_by_logins",
    "cache_update",
    "cache_clean",
    "cache_users",
    "field_contexts",
    "field_filters",
];

/// A fixture label's id (`user:ed`), `string:` for the id as a string, `{"raw": …}` as given.
fn resolve(fixture: &Fixture, value: &Json) -> PhpValue {
    if let Some(raw) = value.get("raw") {
        return php(raw);
    }
    if let Some(label) = value.as_str() {
        if let Some(id) = fixture.id(label) {
            return PhpValue::Int(id);
        }
        if let Some(rest) = label.strip_prefix("string:")
            && let Some(id) = fixture.id(rest)
        {
            return PhpValue::Str(id.to_string().into_bytes());
        }
    }
    php(value)
}

fn threw(e: &UserError) -> Json {
    let (class, message) = match e {
        UserError::Type(m) => ("TypeError".to_string(), m.clone()),
        UserError::Thrown { class, message } => (class.clone(), message.clone()),
        other => ("Exception".to_string(), other.to_string()),
    };
    json!({ "array": [["threw", class], ["message", message]] })
}

/// A Rust stand-in for one of the scenarios' named PHP callbacks, or `None` for one it has none for.
fn stand_in(name: &str) -> Option<Callback> {
    let s = |v: &HookValue| {
        from_hook_value(v).map(|p| speedyspec_php_serialize::semantics::to_php_string(&p))
    };
    Some(match name {
        "speedyspec_compat_users_blank_login" => {
            Callback::rust(name, |_: &[HookValue]| Ok(HookValue::Str(String::new())))
        }
        "speedyspec_compat_users_upper_login" => {
            Callback::rust(name, move |args: &[HookValue]| {
                let text = s(&args[0]).unwrap_or_default().to_ascii_uppercase();
                Ok(HookValue::Str(String::from_utf8_lossy(&text).into_owned()))
            })
        }
        "speedyspec_compat_users_mark" => Callback::rust(name, move |args: &[HookValue]| {
            Ok(match &args[0] {
                HookValue::Str(t) => HookValue::Str(format!("{t}+")),
                HookValue::Bytes(b) => HookValue::Bytes([b.as_slice(), b"+"].concat()),
                other => other.clone(),
            })
        }),
        _ => return None,
    })
}

/// Adds a step's filters; `None` when one of them has no Rust stand-in.
fn add_context(rig: &Rig, context: &Json) -> Option<Vec<(HookName, String, i64)>> {
    let mut added = Vec::new();
    if let Some(filters) = context.get("filters").and_then(Json::as_object) {
        for (hook, spec) in filters {
            let callback = stand_in(spec[0].as_str()?)?;
            let priority = spec[1].as_i64().unwrap_or(10);
            let accepted = spec[2].as_i64().unwrap_or(1);
            let name = HookName::from(hook.as_str());
            HookApi::add_filter(
                rig.hooks.as_ref(),
                &name,
                callback,
                &HookValue::Int(priority),
                accepted,
            )
            .unwrap();
            added.push((name, spec[0].as_str()?.to_owned(), priority));
        }
    }
    if context.get("user").is_some()
        || context.get("blog").is_some()
        || context.get("options").is_some()
    {
        return None;
    }
    Some(added)
}

fn remove_context(rig: &Rig, added: Vec<(HookName, String, i64)>) {
    for (name, callback, priority) in added {
        HookApi::remove_filter(
            rig.hooks.as_ref(),
            &name,
            CallbackId(Some(callback)),
            &HookValue::Int(priority),
        )
        .unwrap();
    }
}

/// `new WP_User( $id )` for the cache scenarios: the data object, and the caps meta read `for_site()` makes.
fn new_user(rig: &Rig, id: &PhpValue) -> Result<Option<PhpValue>, UserError> {
    let ports = rig.ports();
    let Some(data) = get_data_by(&PhpValue::Str(b"id".to_vec()), id, &ports)? else {
        return Ok(None);
    };
    let data = from_hook_value(&data).unwrap();
    let user_id = speedyspec_php_serialize::semantics::to_php_int(id);
    rig.meta
        .get(
            &MetaType::new("user").unwrap(),
            ObjectId(user_id as u64),
            Some(&MetaKey::new(b"wp_capabilities".to_vec())),
            true,
        )
        .map_err(|e| UserError::Hook(e.to_string()))?;
    Ok(Some(data))
}

fn prop(data: &PhpValue, name: &str) -> PhpValue {
    match data {
        PhpValue::Object { properties, .. } => properties
            .iter()
            .find(|(k, _)| matches!(k, speedyspec_php_serialize::PhpKey::Str(s) if s == name.as_bytes()))
            .map(|(_, v)| v.clone())
            .unwrap_or(PhpValue::Null),
        _ => PhpValue::Null,
    }
}

/// Runs one step: its answer in the recording's plain form, or `None` for a step this replay can't run.
fn run(rig: &Rig, fixture: &Fixture, call: &str, args: &[Json]) -> Option<Json> {
    let ports = rig.ports();
    let result: Result<Json, UserError> = match call {
        "compat_user_data_by" => get_data_by(&php(&args[0]), &resolve(fixture, &args[1]), &ports)
            .map(|found| found.map_or(json!(false), |v| plain_hook(&v))),
        "compat_user_field" => sanitize_user_field(
            &php(&args[0]),
            speedyspec_php_serialize::to_hook_value(&php(&args[1])),
            &resolve(fixture, &args[2]),
            &php(&args[3]),
            &ports,
        )
        .map(|v| plain_hook(&v)),
        "compat_user_meta" if args[0] == "get_user_meta" => {
            let a = args[1].as_array().unwrap();
            let id = speedyspec_php_serialize::semantics::to_php_int(&resolve(fixture, &a[0]));
            let key = a
                .get(1)
                .map(|k| MetaKey::new(k.as_str().unwrap().as_bytes().to_vec()));
            rig.meta
                .get(
                    &MetaType::new("user").unwrap(),
                    ObjectId(id.max(0) as u64),
                    key.as_ref(),
                    a.get(2).and_then(Json::as_bool).unwrap_or(false),
                )
                .map(|v| plain(&v))
                .map_err(|e| UserError::Hook(e.to_string()))
        }
        "compat_user_cache" => {
            let op = args[0].as_str().unwrap();
            let arg = args.get(1).cloned().unwrap_or(Json::Null);
            match op {
                "update_user_caches" => {
                    let target = if arg.get("missing").is_some() {
                        PhpValue::Int(999_999)
                    } else if let Some(label) = arg.get("stdclass") {
                        resolve(fixture, label)
                    } else {
                        resolve(fixture, &arg)
                    };
                    let stdclass = arg.get("stdclass").is_some();
                    (|| {
                        let data = if stdclass {
                            get_data_by(&PhpValue::Str(b"id".to_vec()), &target, &ports)?
                                .map(|d| from_hook_value(&d).unwrap())
                        } else {
                            new_user(rig, &target)?
                        };
                        match data {
                            Some(data) => update_user_caches(&data, &ports).map(|()| json!(null)),
                            None if stdclass => Err(UserError::Type("not reached".into())),
                            None => Ok(json!(false)),
                        }
                    })()
                }
                "clean_user_cache" => {
                    let target = match arg.get("object") {
                        Some(label) => resolve(fixture, label),
                        None => resolve(fixture, &arg),
                    };
                    (|| {
                        let Some(data) = new_user(rig, &target)? else {
                            return Ok(json!(null));
                        };
                        let keys = UserCacheKeys {
                            id: PhpValue::Int(speedyspec_php_serialize::semantics::to_php_int(
                                &prop(&data, "ID"),
                            )),
                            login: prop(&data, "user_login"),
                            nicename: prop(&data, "user_nicename"),
                            email: prop(&data, "user_email"),
                        };
                        clean_user_cache(&keys, &HookValue::Null, &ports).map(|()| json!(null))
                    })()
                }
                "cache_users" => {
                    let ids = PhpValue::Array(
                        arg.as_array()
                            .unwrap()
                            .iter()
                            .enumerate()
                            .map(|(i, v)| {
                                (
                                    speedyspec_php_serialize::PhpKey::Int(i as i64),
                                    resolve(fixture, v),
                                )
                            })
                            .collect(),
                    );
                    cache_users(&ids, &ports).map(|()| json!(null))
                }
                "wp_cache_set_users_last_changed" => {
                    set_users_last_changed(&ports).map(|_| json!(null))
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(result.unwrap_or_else(|e| threw(&e)))
}

fn replay(multisite: bool) -> Vec<String> {
    let (catalogue, recording) = support::recording(multisite);
    let fixture = Fixture::from_recording(&recording);
    let mut failures = Vec::new();
    let mut compared = 0;
    for scenario in catalogue["scenarios"].as_array().unwrap() {
        let name = scenario["name"].as_str().unwrap();
        if !SCENARIOS.contains(&name)
            || scenario.get("multisite").is_some_and(|m| m == true) != multisite
        {
            continue;
        }
        let rig = Rig::new(&fixture, multisite);
        for (i, step) in scenario["steps"].as_array().unwrap().iter().enumerate() {
            let call = step["call"].as_str().unwrap();
            if call == "compat_users_read_rows" {
                continue;
            }
            let args = step["args"].as_array().cloned().unwrap_or_default();
            let context = args
                .iter()
                .rev()
                .find(|a| a.get("filters").is_some())
                .cloned()
                .unwrap_or(json!({}));
            let Some(added) = add_context(&rig, &context) else {
                break;
            };
            let Some(got) = run(&rig, &fixture, call, &args) else {
                break;
            };
            remove_context(&rig, added);
            let recorded = &recording["results"][name][i]["returned"];
            let want = if field(recorded, "threw").is_null() {
                field(recorded, "result").clone()
            } else {
                recorded.clone()
            };
            compared += 1;
            if got != want {
                failures.push(format!(
                    "{name} step {i} result\n  want: {want}\n  got:  {got}"
                ));
            }
            let want_cache = field(recorded, "cache");
            if !want_cache.is_null() {
                let got_cache = rig.cache_report(&fixture);
                if &got_cache != want_cache {
                    failures.push(format!(
                        "{name} step {i} cache\n  want: {want_cache}\n  got:  {got_cache}"
                    ));
                }
            }
        }
    }
    println!(
        "{} steps compared ({})",
        compared,
        if multisite {
            "multisite"
        } else {
            "single site"
        }
    );
    failures
}

#[test]
fn read_replays_single_site() {
    let failures = replay(false);
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn read_replays_multisite() {
    let failures = replay(true);
    assert!(
        failures.is_empty(),
        "{} differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
