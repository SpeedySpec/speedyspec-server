//! query.php's old-slug redirect against WordPress 7.2-RC2's recording (compat/query-functions).

mod support;

use std::collections::BTreeMap;

use speedyspec_php_serialize::{PhpValue, to_hook_value};
use speedyspec_wp_query::php_builtins::call;
use speedyspec_wp_query_contracts::QueryState;
use support::fn_replay::{FnCheck, FnGroup, replay_functions};
use support::fn_site::FnWorld;
use support::run::CacheCall;
use support::site::SiteStrings;
use support::{assoc, s};

/// The replayed steps of `group`: each must match, and exactly `replayed` of them run (so a step that starts being
/// skipped fails the test); the skips are tallied by reason and printed.
fn assert_group(group: FnGroup, replayed: usize) {
    let checks: Vec<FnCheck> = replay_functions(group);
    let mut skips: BTreeMap<&str, usize> = BTreeMap::new();
    let mut failed = Vec::new();
    let (mut ran, mut statements) = (0, 0);
    for check in &checks {
        statements += check.statements;
        match &check.outcome {
            Err(reason) => *skips.entry(reason).or_default() += 1,
            Ok(differences) => {
                ran += 1;
                if !differences.is_empty() {
                    failed.push(format!(
                        "{}:\n  {}",
                        check.context,
                        differences.join("\n  ")
                    ));
                }
            }
        }
    }
    eprintln!(
        "{group:?}: {} steps, {ran} replayed, {} skipped, {statements} port statements passed over",
        checks.len(),
        checks.len() - ran
    );
    for (reason, n) in &skips {
        eprintln!("  skipped {n}: {reason}");
    }
    assert!(
        failed.is_empty(),
        "{} of {ran} steps differ:\n{}",
        failed.len(),
        failed.join("\n")
    );
    assert_eq!(ran, replayed, "the {group:?} steps replayed");
}

// ---- Task 4: wp_old_slug_redirect() ----

#[test]
fn old_slug_matches_recording() {
    assert_group(FnGroup::OldSlug, 61);
}

/// `_find_post_by_old_slug()`'s cache key is `find_post_by_old_slug:` and the md5 of the prepared statement, byte
/// for byte as PHP's `md5()` makes it: the recording's key for `old-five`, and the key the Rust side reads for a
/// dated lookup equal to the md5 of the statement it ran.
#[test]
fn old_slug_cache_key_bytes() {
    let world = FnWorld::new();
    let query_vars = |pairs: Vec<(&str, PhpValue)>| QueryState {
        query_vars: Some(assoc(pairs)),
        ..QueryState::default()
    };
    let this = world.loop_api.native(to_hook_value(&s("q")));
    let cases = [
        (
            query_vars(vec![("name", s("old-five"))]),
            "SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'old-five'",
            Some("find_post_by_old_slug:55205873a0790c20c6005a73ffe5cbeb"),
        ),
        (
            query_vars(vec![
                ("name", s("foo-bar")),
                ("year", PhpValue::Int(2016)),
                ("monthnum", s("12")),
                ("day", PhpValue::Int(4)),
            ]),
            "SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'foo-bar' AND YEAR(post_date) = 2016 AND MONTH(post_date) = 12 AND DAYOFMONTH(post_date) = 4",
            Some("find_post_by_old_slug:1197e3ba1a2c249472ac099c337b998c"),
        ),
        (
            query_vars(vec![("name", s("it's \"quoted\""))]),
            "SELECT post_id FROM wp_postmeta, wp_posts WHERE ID = post_id AND post_type = 'post' AND meta_key = '_wp_old_slug' AND meta_value = 'it\\'s \\\"quoted\\\"'",
            None,
        ),
    ];
    for (mut state, sql, recorded) in cases {
        world.wpdb.expect(Vec::new());
        world.cache.take_calls();
        let id = world
            .redirect
            .find_post_by_old_slug(Some((&this, &mut state)), &s("post"))
            .unwrap();
        assert_eq!(id, 0);
        let ran = world.wpdb.ran.borrow().clone();
        assert_eq!(ran, vec![sql.as_bytes().to_vec()], "the statement's bytes");
        let md5 = call(&SiteStrings, "md5", &[PhpValue::Str(ran[0].clone())]).unwrap();
        let PhpValue::Str(md5) = md5 else {
            unreachable!()
        };
        let key = format!("find_post_by_old_slug:{}", String::from_utf8(md5).unwrap());
        if let Some(recorded) = recorded {
            assert_eq!(key, recorded, "PHP's md5 of the statement");
        }
        let read: Vec<String> = world
            .cache
            .take_calls()
            .into_iter()
            .filter_map(|c| match c {
                CacheCall::Get { group, key } if group == "post-queries" => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(read, vec![key.clone()], "the key read");
        let stored = world.cache.held("post-queries", &key).expect("stored");
        assert_eq!(
            support::parse::field(&stored, "data"),
            Some(&PhpValue::Int(0)),
            "the answer stored"
        );
    }
}
