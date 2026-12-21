//! Every native function with a WordPress name declares WordPress's parameters: the same names, the same optional
//! parameters with the same defaults, so PHP 8 named arguments reach the native as they reach WordPress's PHP.
//!
//! The probe (`fixtures/native_signatures.php`) reads every function declaration in the pinned stock release
//! (7.2-RC2), declares each again under another name, and compares its reflection with the native's. Needs the test
//! MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`), so the worker declares its database areas too; no tables are read. A second
//! probe (`fixtures/native_named_calls.php`) calls natives with named arguments and compares each result with the
//! positional call.

mod support;

use std::path::PathBuf;

/// The pinned stock WordPress release, fetched once by speedyspec-compat.
fn stock_release() -> PathBuf {
    let release =
        speedyspec_compat::wordpress_release(&speedyspec_compat::area_wordpress("plugin-headers"))
            .expect("the pinned release");
    std::fs::canonicalize(release).unwrap()
}

#[tokio::test(flavor = "current_thread")]
async fn natives_declare_wordpress_parameters() {
    let Some(env) = support::mysql_env("nativesig_") else {
        println!("skip: SPEEDYSPEC_TEST_MYSQL_URL is not set");
        return;
    };
    let release = stock_release();
    let dir = tempfile::tempdir().unwrap();
    let site = std::fs::canonicalize(dir.path()).unwrap().join("site");
    std::fs::create_dir_all(site.join("wp-content/plugins")).unwrap();
    let probe = site.join("wp-content/native_signatures.php");
    let calls = site.join("wp-content/native_named_calls.php");
    std::fs::write(&calls, include_str!("fixtures/native_named_calls.php")).unwrap();
    let source = include_str!("fixtures/native_signatures.php").replacen(
        "<?php",
        &format!(
            "<?php\ndefine('SS_RELEASE', '{}/');",
            release.display().to_string().replace('\'', "\\'")
        ),
        1,
    );
    std::fs::write(&probe, source).unwrap();

    let mut worker = support::spawn(dir.path(), &release, Some(&site), &env);
    worker.ready().await;
    let answer = worker
        .get(&probe, "/wp-content/native_signatures.php")
        .await;
    let body = answer.body();
    let Some((_, json)) = body.split_once("report:") else {
        panic!("no report: {body}");
    };
    let report: serde_json::Value = serde_json::from_str(json.trim()).expect("the report");
    let checked = report["checked"].as_array().map_or(0, Vec::len);
    println!("checked {checked} natives");
    assert!(checked > 0, "no native was checked: {body}");
    for key in ["mismatches", "twin_error"] {
        let found = &report[key];
        assert!(
            found.as_object().is_none_or(serde_json::Map::is_empty)
                && found.as_array().is_none_or(Vec::is_empty),
            "{key}: {}",
            serde_json::to_string_pretty(found).unwrap()
        );
    }

    let answer = worker
        .get(&calls, "/wp-content/native_named_calls.php")
        .await;
    let body = answer.body();
    let Some((_, rest)) = body.split_once("calls:") else {
        panic!("no report: {body}");
    };
    let (json, count) = rest.trim().rsplit_once(':').expect("the case count");
    println!("{count} named calls");
    assert_eq!(
        json, "[]",
        "named calls that differ from the positional call: {json}"
    );
}
