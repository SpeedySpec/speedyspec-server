//! `VaultKvStorage`: the KV v2 layout, check-and-set as `Conflict`, and the contracts' storage suite on OpenBao.

mod support;

use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets_contracts::conformance::storage_suite;
use speedyspec_secrets_contracts::{Scope, SecretName, SecretStorage, SecretsError};
use speedyspec_secrets_vault::client::Method;
use speedyspec_secrets_vault::kv::VaultKvStorage;
use support::{admin_get, admin_post, fake_client, real, real_client, record, unique};

const SITE: Scope = Scope::Site {
    network: 1,
    blog: 5,
};
const NETWORK: Scope = Scope::Network { network: 1 };

fn name(n: &str) -> SecretName {
    SecretName::new(n).unwrap()
}

fn stored(r: &speedyspec_secrets_contracts::SealedRecord, version: u64) -> String {
    serde_json::json!({
        "data": {
            "data": { "record": STANDARD.encode(r.to_bytes().unwrap()) },
            "metadata": { "version": version, "deletion_time": "", "destroyed": false }
        }
    })
    .to_string()
}

#[test]
fn paths_match_the_layout() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(404, r#"{"errors":[]}"#);
    fake.answer(404, r#"{"errors":[]}"#);
    assert!(kv.load(&SITE, &name("smtp.password")).unwrap().is_none());
    assert!(kv.load(&NETWORK, &name("smtp.password")).unwrap().is_none());
    let sent = fake.requests();
    assert_eq!(sent[0].path, "secret/data/speedyspec/1/5/smtp.password");
    assert_eq!(
        sent[1].path,
        "secret/data/speedyspec/1/network/smtp.password"
    );
    assert_eq!(sent[0].method, Method::Get);
}

#[test]
fn body_holds_only_the_sealed_record() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    let r = record(1, b"ciphertext");
    fake.answer(200, "{}");
    kv.store(&SITE, &name("api"), &r).unwrap();
    let sent = fake.requests();
    assert_eq!(sent[0].method, Method::Post);
    let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(
        body,
        serde_json::json!({ "data": { "record": STANDARD.encode(r.to_bytes().unwrap()) } })
    );
}

#[test]
fn cas_mismatch_is_conflict() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    let current = record(1, b"c");
    fake.answer(200, &stored(&current, 3));
    fake.answer(
        400,
        r#"{"errors":["check-and-set parameter did not match the current version"]}"#,
    );
    let got = kv.store_if(&SITE, &name("api"), Some(&current), &record(2, b"c"));
    assert!(matches!(got, Err(SecretsError::Conflict)), "{got:?}");
    let sent = fake.requests();
    let body: serde_json::Value = serde_json::from_str(sent[1].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["options"]["cas"], 3);
}

#[test]
fn stored_compare_mismatch_is_conflict_without_write() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(200, &stored(&record(9, b"other"), 4));
    let got = kv.store_if(
        &SITE,
        &name("api"),
        Some(&record(1, b"c")),
        &record(2, b"c"),
    );
    assert!(matches!(got, Err(SecretsError::Conflict)), "{got:?}");
    assert!(fake.requests().iter().all(|r| r.method != Method::Post));

    // A create over an existing record also conflicts without writing.
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(200, &stored(&record(9, b"other"), 4));
    let got = kv.store_if(&SITE, &name("api"), None, &record(2, b"c"));
    assert!(matches!(got, Err(SecretsError::Conflict)), "{got:?}");
    assert!(fake.requests().iter().all(|r| r.method != Method::Post));
}

#[test]
fn soft_deleted_is_none() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(
        404,
        r#"{"data":{"data":null,"metadata":{"version":2,"deletion_time":"2026-12-01T00:00:00Z","destroyed":false}}}"#,
    );
    assert!(kv.load(&SITE, &name("api")).unwrap().is_none());
}

#[test]
fn create_after_soft_delete_sets_cas_to_that_version() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(404, r#"{"data":{"data":null,"metadata":{"version":2}}}"#);
    fake.answer(200, r#"{"data":{"current_version":2,"versions":{}}}"#);
    // Vault itself says version 2 is gone.
    fake.answer(404, r#"{"data":{"data":null,"metadata":{"version":2}}}"#);
    fake.answer(200, "{}");
    kv.store_if(&SITE, &name("api"), None, &record(1, b"c"))
        .unwrap();
    let sent = fake.requests();
    assert_eq!(sent[1].path, "secret/metadata/speedyspec/1/5/api");
    assert_eq!(sent[2].path, "secret/data/speedyspec/1/5/api?version=2");
    let body: serde_json::Value = serde_json::from_str(sent[3].body.as_deref().unwrap()).unwrap();
    assert_eq!(body["options"]["cas"], 2);
}

#[test]
fn a_create_racing_another_write_conflicts() {
    // The data read finds nothing; by the metadata read another replica has written version 1, which is live.
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(404, r#"{"errors":[]}"#);
    fake.answer(200, r#"{"data":{"current_version":1,"versions":{}}}"#);
    fake.answer(200, &stored(&record(5, b"theirs"), 1));
    let got = kv.store_if(&SITE, &name("api"), None, &record(1, b"c"));
    assert!(matches!(got, Err(SecretsError::Conflict)), "{got:?}");
    assert!(fake.requests().iter().all(|r| r.method != Method::Post));
}

#[test]
fn a_live_version_with_a_future_deletion_time_conflicts() {
    // With delete_version_after, every live version carries a deletion time in the future. Only Vault's own
    // answer for that version says whether it is gone.
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(404, r#"{"errors":[]}"#);
    fake.answer(
        200,
        r#"{"data":{"current_version":1,"versions":{"1":{"deletion_time":"2999-01-01T00:00:00Z","destroyed":false}}}}"#,
    );
    fake.answer(200, &stored(&record(5, b"theirs"), 1));
    let got = kv.store_if(&SITE, &name("api"), None, &record(1, b"c"));
    assert!(matches!(got, Err(SecretsError::Conflict)), "{got:?}");
    assert!(fake.requests().iter().all(|r| r.method != Method::Post));
}

#[test]
fn undecodable_record_is_tampered() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(
        200,
        r#"{"data":{"data":{"record":"not base64!"},"metadata":{"version":1}}}"#,
    );
    assert!(matches!(
        kv.load(&SITE, &name("api")),
        Err(SecretsError::Tampered)
    ));
    fake.answer(
        200,
        &format!(
            r#"{{"data":{{"data":{{"record":"{}"}},"metadata":{{"version":1}}}}}}"#,
            STANDARD.encode(b"not a record")
        ),
    );
    assert!(matches!(
        kv.load(&SITE, &name("api")),
        Err(SecretsError::Tampered)
    ));
}

#[test]
fn delete_reports_whether_there_was_one() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(404, r#"{"errors":[]}"#);
    assert!(!kv.delete(&SITE, &name("api")).unwrap());
    fake.answer(200, r#"{"data":{"current_version":1}}"#);
    fake.answer(204, "");
    assert!(kv.delete(&SITE, &name("api")).unwrap());
    let sent = fake.requests();
    assert_eq!(sent[2].method, Method::Delete);
    assert_eq!(sent[2].path, "secret/metadata/speedyspec/1/5/api");
}

#[test]
fn names_skip_folders_and_invalid_names() {
    let (fake, client) = fake_client();
    let kv = VaultKvStorage::new(client, "secret", "speedyspec");
    fake.answer(
        200,
        r#"{"data":{"keys":["api","smtp.password","sub/","Not Valid"]}}"#,
    );
    let names: Vec<String> = kv
        .names(&SITE)
        .unwrap()
        .iter()
        .map(|n| n.as_str().to_owned())
        .collect();
    assert_eq!(names, ["api", "smtp.password"]);
    assert_eq!(fake.requests()[0].method, Method::List);
    assert_eq!(fake.requests()[0].path, "secret/metadata/speedyspec/1/5");

    fake.answer(404, r#"{"errors":[]}"#);
    assert!(kv.names(&NETWORK).unwrap().is_empty());
}

#[test]
fn storage_suite_on_vault() {
    let Some(config) = real() else { return };
    storage_suite(|| {
        Rc::new(VaultKvStorage::new(
            real_client(&config),
            "secret",
            &unique("speedyspec-test"),
        )) as Rc<dyn SecretStorage>
    });
}

#[test]
fn concurrent_writers_lose_nothing() {
    let Some(config) = real() else { return };
    let prefix = unique("speedyspec-test");
    let key = name("counter");
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let (addr, prefix, key) = (config.addr.clone(), prefix.clone(), key.clone());
            std::thread::spawn(move || {
                let config = support::config(&addr, "root");
                let kv = VaultKvStorage::new(real_client(&config), "secret", &prefix);
                for _ in 0..20 {
                    loop {
                        let current = kv.load(&SITE, &key).unwrap();
                        let n = current.as_ref().map_or(0, |r| r.current().created_at());
                        match kv.store_if(&SITE, &key, current.as_ref(), &record(n + 1, b"c")) {
                            Ok(()) => break,
                            Err(SecretsError::Conflict) => {}
                            Err(e) => panic!("{e:?}"),
                        }
                    }
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    let kv = VaultKvStorage::new(real_client(&config), "secret", &prefix);
    assert_eq!(
        kv.load(&SITE, &key)
            .unwrap()
            .unwrap()
            .current()
            .created_at(),
        40
    );
}

#[test]
fn delete_removes_every_version() {
    let Some(config) = real() else { return };
    let prefix = unique("speedyspec-test");
    let kv = VaultKvStorage::new(real_client(&config), "secret", &prefix);
    kv.store(&SITE, &name("api"), &record(1, b"a")).unwrap();
    kv.store(&SITE, &name("api"), &record(2, b"b")).unwrap();
    assert!(kv.delete(&SITE, &name("api")).unwrap());
    assert!(admin_get(&config, &format!("secret/metadata/{prefix}/1/5/api")).is_none());
}

#[test]
fn store_if_after_an_outside_soft_delete() {
    let Some(config) = real() else { return };
    let prefix = unique("speedyspec-test");
    let kv = VaultKvStorage::new(real_client(&config), "secret", &prefix);
    kv.store(&SITE, &name("api"), &record(1, b"a")).unwrap();
    // Someone deletes the latest version through the data path (a soft delete).
    let path = format!("secret/data/{prefix}/1/5/api");
    support::admin(
        &config,
        speedyspec_secrets_vault::client::VaultRequest::new(Method::Delete, path, None),
    );
    assert!(kv.load(&SITE, &name("api")).unwrap().is_none());
    kv.store_if(&SITE, &name("api"), None, &record(2, b"b"))
        .unwrap();
    assert_eq!(
        kv.load(&SITE, &name("api"))
            .unwrap()
            .unwrap()
            .current()
            .created_at(),
        2
    );
    let _ = admin_post;
}
