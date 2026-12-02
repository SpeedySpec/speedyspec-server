//! `TransitKeyring`: the scope as the derivation context, the refusal table (`KeyMismatch` versus `Tampered`), and
//! the contracts' keyring suite on OpenBao.

mod support;

use std::rc::Rc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets_contracts::conformance::keyring_suite;
use speedyspec_secrets_contracts::{DataKey, Keyring, Scope, SecretsError, WrappedKey};
use speedyspec_secrets_vault::client::Method;
use speedyspec_secrets_vault::transit::TransitKeyring;
use support::{admin_post, fake_client, real, real_client, unique};

const SITE: Scope = Scope::Site {
    network: 1,
    blog: 5,
};

fn key() -> DataKey {
    DataKey::from_slice(&[9; 32]).unwrap()
}

fn transit(fake: &Rc<speedyspec_secrets_vault::client::VaultClient>) -> TransitKeyring {
    TransitKeyring::new(fake.clone(), "transit", "speedyspec")
}

#[test]
fn id_names_mount_and_key() {
    let (_, client) = fake_client();
    assert_eq!(transit(&client).id(), "vault-transit:transit/speedyspec");
}

#[test]
fn context_is_the_scope_label() {
    let (fake, client) = fake_client();
    fake.answer(
        200,
        r#"{"data":{"ciphertext":"vault:v3:AAAA","key_version":3}}"#,
    );
    let wrapped = transit(&client).wrap(&SITE, &key()).unwrap();
    assert_eq!(wrapped.keyring(), "vault-transit:transit/speedyspec");
    assert_eq!(wrapped.key_id(), "v3");
    assert_eq!(wrapped.bytes(), b"vault:v3:AAAA");
    let sent = fake.requests();
    assert_eq!(sent[0].method, Method::Post);
    assert_eq!(sent[0].path, "transit/encrypt/speedyspec");
    let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(
        STANDARD.decode(body["context"].as_str().unwrap()).unwrap(),
        b"site:1:5"
    );
    assert_eq!(
        STANDARD
            .decode(body["plaintext"].as_str().unwrap())
            .unwrap(),
        [9; 32]
    );
}

#[test]
fn foreign_keyring_is_key_mismatch_without_a_call() {
    let (fake, client) = fake_client();
    let keyring = transit(&client);
    for other in [
        "local",
        "vault-transit:transit/other",
        "vault-transit:other/speedyspec",
    ] {
        let wrapped = WrappedKey::new(other, "v1", b"vault:v1:AAAA".to_vec());
        assert!(matches!(
            keyring.unwrap(&SITE, &wrapped),
            Err(SecretsError::KeyMismatch)
        ));
        assert!(matches!(
            keyring.rewrap(&SITE, &wrapped),
            Err(SecretsError::KeyMismatch)
        ));
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn a_malformed_ciphertext_is_tampered_without_a_call() {
    let (fake, client) = fake_client();
    let keyring = transit(&client);
    let id = keyring.id().to_owned();
    for bytes in [
        b"not-a-ciphertext".to_vec(),
        b"vault:vX:AAAA".to_vec(),
        vec![0xff, 0xfe],
    ] {
        let wrapped = WrappedKey::new(id.clone(), "v1", bytes);
        assert!(matches!(
            keyring.unwrap(&SITE, &wrapped),
            Err(SecretsError::Tampered)
        ));
    }
    assert!(fake.requests().is_empty());
}

#[test]
fn a_key_id_other_than_the_ciphertext_version_is_key_mismatch_without_a_call() {
    // The port's table: a key id this keyring doesn't hold is KeyMismatch.
    let (fake, client) = fake_client();
    let keyring = transit(&client);
    for key_id in ["v2", "v1-retired", ""] {
        let wrapped = WrappedKey::new(keyring.id(), key_id, b"vault:v1:AAAA".to_vec());
        assert!(matches!(
            keyring.unwrap(&SITE, &wrapped),
            Err(SecretsError::KeyMismatch)
        ));
        assert!(matches!(
            keyring.rewrap(&SITE, &wrapped),
            Err(SecretsError::KeyMismatch)
        ));
    }
    assert!(fake.requests().is_empty());
}

fn wrapped_here(keyring: &TransitKeyring) -> WrappedKey {
    WrappedKey::new(keyring.id(), "v1", b"vault:v1:AAAA".to_vec())
}

#[test]
fn missing_version_is_key_mismatch() {
    for message in [
        "ciphertext or signature version is disallowed by policy (too old)",
        "invalid ciphertext: version is too new",
        "encryption key not found",
    ] {
        let (fake, client) = fake_client();
        let keyring = transit(&client);
        fake.answer(400, &serde_json::json!({ "errors": [message] }).to_string());
        let got = keyring.unwrap(&SITE, &wrapped_here(&keyring));
        assert!(
            matches!(got, Err(SecretsError::KeyMismatch)),
            "{message}: {got:?}"
        );
    }
}

#[test]
fn auth_failure_is_tampered() {
    for message in [
        "cipher: message authentication failed",
        "invalid ciphertext: could not decode base64",
    ] {
        let (fake, client) = fake_client();
        let keyring = transit(&client);
        fake.answer(400, &serde_json::json!({ "errors": [message] }).to_string());
        let got = keyring.unwrap(&SITE, &wrapped_here(&keyring));
        assert!(
            matches!(got, Err(SecretsError::Tampered)),
            "{message}: {got:?}"
        );
    }
}

#[test]
fn unwrap_decodes_the_data_key() {
    let (fake, client) = fake_client();
    let keyring = transit(&client);
    fake.answer(
        200,
        &serde_json::json!({ "data": { "plaintext": STANDARD.encode([7u8; 32]) } }).to_string(),
    );
    let got = keyring.unwrap(&SITE, &wrapped_here(&keyring)).unwrap();
    assert_eq!(got.as_bytes(), &[7u8; 32]);
    // A plaintext that isn't a 32-byte key is tampering.
    fake.answer(
        200,
        &serde_json::json!({ "data": { "plaintext": STANDARD.encode([7u8; 5]) } }).to_string(),
    );
    assert!(matches!(
        keyring.unwrap(&SITE, &wrapped_here(&keyring)),
        Err(SecretsError::Tampered)
    ));
}

#[test]
fn fingerprint_shape() {
    let (fake, client) = fake_client();
    fake.answer(
        200,
        &serde_json::json!({ "data": { "hmac": format!("vault:v1:{}", STANDARD.encode([0xab_u8; 32])) } })
            .to_string(),
    );
    let fp = transit(&client).fingerprint(&SITE, b"value").unwrap();
    assert_eq!(fp, "abababababababab");
    let sent = fake.requests();
    assert_eq!(sent[0].path, "transit/hmac/speedyspec/sha2-256");
    let body: serde_json::Value = serde_json::from_str(sent[0].body.as_deref().unwrap()).unwrap();
    assert_eq!(
        STANDARD.decode(body["input"].as_str().unwrap()).unwrap(),
        b"site:1:5\0value"
    );
}

#[test]
fn errors_carry_no_key_material() {
    let (fake, client) = fake_client();
    let keyring = transit(&client);
    fake.answer(500, r#"{"errors":["internal"]}"#);
    let err = keyring.wrap(&SITE, &key()).unwrap_err();
    let text = format!("{err} {err:?}");
    assert!(!text.contains(&STANDARD.encode([9u8; 32])), "{text}");
    assert!(matches!(err, SecretsError::Unavailable(_)), "{err:?}");
}

/// A fresh derived Transit key on the test Vault.
fn real_keyring() -> Option<(speedyspec_secrets_vault::config::VaultConfig, String)> {
    let config = real()?;
    let _ = admin_post(
        &config,
        "sys/mounts/transit",
        serde_json::json!({ "type": "transit" }),
    );
    let name = unique("speedyspec-test");
    admin_post(
        &config,
        &format!("transit/keys/{name}"),
        serde_json::json!({ "derived": true }),
    );
    Some((config, name))
}

#[test]
fn keyring_suite_on_vault() {
    let Some((config, name)) = real_keyring() else {
        return;
    };
    keyring_suite(|| {
        Rc::new(TransitKeyring::new(real_client(&config), "transit", &name)) as Rc<dyn Keyring>
    });
}

#[test]
fn rotation_moves_to_latest_version() {
    let Some((config, name)) = real_keyring() else {
        return;
    };
    let keyring = TransitKeyring::new(real_client(&config), "transit", &name);
    let original = keyring.wrap(&SITE, &key()).unwrap();
    assert_eq!(original.key_id(), "v1");

    admin_post(
        &config,
        &format!("transit/keys/{name}/rotate"),
        serde_json::json!({}),
    );
    let rewrapped = keyring.rewrap(&SITE, &original).unwrap();
    assert_eq!(rewrapped.key_id(), "v2");
    assert_eq!(
        keyring.unwrap(&SITE, &rewrapped).unwrap().as_bytes(),
        key().as_bytes()
    );
    // A fresh wrap names the latest version too, so SecretsApi::rotate_secret skips rewrapped records.
    assert_eq!(keyring.wrap(&SITE, &key()).unwrap().key_id(), "v2");

    admin_post(
        &config,
        &format!("transit/keys/{name}/config"),
        serde_json::json!({ "min_decryption_version": 2 }),
    );
    assert!(matches!(
        keyring.unwrap(&SITE, &original),
        Err(SecretsError::KeyMismatch)
    ));
}

#[test]
fn scopes_do_not_cross() {
    let Some((config, name)) = real_keyring() else {
        return;
    };
    let keyring = TransitKeyring::new(real_client(&config), "transit", &name);
    let wrapped = keyring.wrap(&SITE, &key()).unwrap();
    let other = Scope::Site {
        network: 1,
        blog: 6,
    };
    assert!(matches!(
        keyring.unwrap(&other, &wrapped),
        Err(SecretsError::Tampered)
    ));
    assert!(matches!(
        keyring.unwrap(&Scope::Network { network: 1 }, &wrapped),
        Err(SecretsError::Tampered)
    ));
}
