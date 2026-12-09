//! The dedicated master key's source, the local keyring and the environment configuration.
#![cfg(unix)]

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Barrier};

use speedyspec_secrets::{
    KEY_ENV, KEY_GENERATE_ENV, KEY_PREVIOUS_ENV, KeyGeneration, KeyringKind, LocalKeyring,
    MasterKeySource, ResolvedKeys, STORAGE_ENV, SecretsConfig, StorageKind,
};
use speedyspec_secrets_contracts::conformance::keyring_suite;
use speedyspec_secrets_contracts::{DataKey, Keyring, Scope, SecretsError};
use speedyspec_secrets_sodium::SodiumCipher;

/// 32 bytes of 0x07, base64.
const KEY_A: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=";
/// 32 bytes of 0x09, base64.
const KEY_B: &str = "CQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQk=";

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> + use<> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |name| vars.get(name).cloned()
}

fn source() -> MasterKeySource {
    MasterKeySource::new(Rc::new(SodiumCipher::new()))
}

fn resolve(vars: &[(&str, &str)], dir: &Path) -> Result<ResolvedKeys, SecretsError> {
    source().resolve(&env(vars), dir)
}

fn keyring(keys: ResolvedKeys) -> LocalKeyring {
    let cipher = Rc::new(SodiumCipher::new());
    LocalKeyring::new(keys, cipher.clone(), cipher)
}

fn key(byte: u8) -> DataKey {
    DataKey::from_slice(&[byte; 32]).unwrap()
}

fn keys(current: u8, previous: Option<u8>) -> ResolvedKeys {
    ResolvedKeys {
        current: key(current),
        previous: previous.map(key),
        generated: None,
    }
}

fn key_file(dir: &Path) -> std::path::PathBuf {
    dir.join("secrets").join("master.key")
}

/// Writes the key file as an operator would: `secrets/` 0700, the file 0600.
fn write_key_file(site: &Path, contents: &str) -> std::path::PathBuf {
    let dir = site.join("secrets");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let path = key_file(site);
    std::fs::write(&path, contents).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    path
}

/// The `Invalid` message, which must name `path` and say `reason`.
fn refused(got: Result<ResolvedKeys, SecretsError>, path: &Path, reason: &str) {
    match got {
        Err(SecretsError::Invalid(m)) => {
            assert!(m.contains(&path.display().to_string()), "{m}");
            assert!(m.contains(reason), "{m}");
        }
        other => panic!("expected Invalid, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn env_key_wins_over_file() {
    let dir = tempfile::tempdir().unwrap();
    write_key_file(dir.path(), &format!("{KEY_B}\n"));

    let got = resolve(&[(KEY_ENV, KEY_A)], dir.path()).unwrap();
    assert_eq!(got.current.as_bytes(), &[7u8; 32]);
    assert!(got.previous.is_none());
    assert!(got.generated.is_none());

    let from_file = resolve(&[], dir.path()).unwrap();
    assert_eq!(from_file.current.as_bytes(), &[9u8; 32]);
    assert!(from_file.generated.is_none());

    let rotating = resolve(&[(KEY_ENV, KEY_A), (KEY_PREVIOUS_ENV, KEY_B)], dir.path()).unwrap();
    assert_eq!(rotating.previous.unwrap().as_bytes(), &[9u8; 32]);
}

#[test]
fn generates_when_missing() {
    let dir = tempfile::tempdir().unwrap();
    let first = resolve(&[], dir.path()).unwrap();
    let path = key_file(dir.path());
    assert_eq!(first.generated.as_deref(), Some(path.as_path()));

    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    let dir_mode = std::fs::metadata(path.parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(dir_mode & 0o777, 0o700);
    // Only the key file is left behind.
    assert_eq!(
        std::fs::read_dir(path.parent().unwrap()).unwrap().count(),
        1
    );

    let second = resolve(&[], dir.path()).unwrap();
    assert!(second.generated.is_none());
    assert_eq!(second.current.as_bytes(), first.current.as_bytes());
}

#[test]
fn concurrent_first_boot_shares_one_key() {
    let dir = tempfile::tempdir().unwrap();
    let barrier = Arc::new(Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let site = dir.path().to_path_buf();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let source = source();
                barrier.wait();
                let got = source.resolve(&env(&[]), &site).unwrap();
                (*got.current.as_bytes(), got.generated.is_some())
            })
        })
        .collect();
    let results: Vec<_> = threads.into_iter().map(|t| t.join().unwrap()).collect();
    assert!(results.iter().all(|(k, _)| *k == results[0].0));
    assert_eq!(
        results.iter().filter(|(_, generated)| *generated).count(),
        1
    );
    let on_disk = resolve(&[], dir.path()).unwrap();
    assert_eq!(on_disk.current.as_bytes(), &results[0].0);
}

#[test]
fn bad_key_file_is_invalid_and_names_path() {
    let dir = tempfile::tempdir().unwrap();
    for bad in ["not base64 at all", "BwcHBwcH", "", &"A".repeat(400)] {
        let path = write_key_file(dir.path(), bad);
        refused(resolve(&[], dir.path()), &path, "32 bytes of base64");
    }
}

#[test]
fn symlinked_key_file_refused() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let real = write_key_file(elsewhere.path(), KEY_A);
    write_key_file(dir.path(), KEY_B);
    let path = key_file(dir.path());
    std::fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    refused(resolve(&[], dir.path()), &path, "is a symlink");
}

#[test]
fn group_readable_key_file_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_key_file(dir.path(), KEY_A);
    for mode in [0o640, 0o604, 0o660] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        refused(
            resolve(&[], dir.path()),
            &path,
            "mode allows group or other access",
        );
    }
}

#[test]
fn symlinked_secrets_dir_refused() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    write_key_file(elsewhere.path(), KEY_A);
    let secrets = dir.path().join("secrets");
    std::os::unix::fs::symlink(elsewhere.path().join("secrets"), &secrets).unwrap();
    refused(resolve(&[], dir.path()), &secrets, "is a symlink");
}

#[test]
fn loose_secrets_dir_refused() {
    let dir = tempfile::tempdir().unwrap();
    write_key_file(dir.path(), KEY_A);
    let secrets = dir.path().join("secrets");
    for mode in [0o770, 0o702, 0o777] {
        std::fs::set_permissions(&secrets, std::fs::Permissions::from_mode(mode)).unwrap();
        refused(
            resolve(&[], dir.path()),
            &secrets,
            "mode allows group or other write",
        );
    }
}

#[test]
fn stale_temp_files_removed() {
    let dir = tempfile::tempdir().unwrap();
    write_key_file(dir.path(), KEY_A);
    let secrets = dir.path().join("secrets");
    let stale = secrets.join(".master.key.0123abcd.42.tmp");
    let fresh = secrets.join(".master.key.4567ef01.43.tmp");
    let other = secrets.join("notes.tmp");
    for p in [&stale, &fresh, &other] {
        std::fs::write(p, "x").unwrap();
    }
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
    std::fs::File::options()
        .write(true)
        .open(&stale)
        .unwrap()
        .set_modified(old)
        .unwrap();

    assert_eq!(
        resolve(&[], dir.path()).unwrap().current.as_bytes(),
        &[7u8; 32]
    );
    assert!(!stale.exists());
    assert!(fresh.exists());
    assert!(other.exists());
}

#[test]
fn same_blog_other_network_is_tampered() {
    let ring = keyring(keys(7, None));
    let data = key(0x42);
    let wrapped = ring
        .wrap(
            &Scope::Site {
                network: 1,
                blog: 2,
            },
            &data,
        )
        .unwrap();
    assert!(matches!(
        ring.unwrap(
            &Scope::Site {
                network: 2,
                blog: 2
            },
            &wrapped
        ),
        Err(SecretsError::Tampered)
    ));
}

#[test]
fn empty_env_value_means_default() {
    let dir = tempfile::tempdir().unwrap();
    write_key_file(dir.path(), KEY_A);
    let empty = [
        (KEY_ENV, ""),
        (KEY_PREVIOUS_ENV, ""),
        (STORAGE_ENV, ""),
        ("SPEEDYSPEC_SECRETS_KEYRING", ""),
        (KEY_GENERATE_ENV, ""),
    ];
    let got = resolve(&empty, dir.path()).unwrap();
    assert_eq!(got.current.as_bytes(), &[7u8; 32]);
    assert!(got.previous.is_none());
    assert_eq!(
        SecretsConfig::from_env(&env(&empty)).unwrap(),
        SecretsConfig::default()
    );
}

#[test]
fn keyring_suite_passes_for_local() {
    keyring_suite(|| Rc::new(keyring(keys(7, None))) as Rc<dyn Keyring>);
    keyring_suite(|| Rc::new(keyring(keys(7, Some(9)))) as Rc<dyn Keyring>);
}

#[test]
fn scopes_refuse_each_other() {
    let ring = keyring(keys(7, None));
    let data = key(0x42);
    let scopes = [
        Scope::Site {
            network: 1,
            blog: 1,
        },
        Scope::Site {
            network: 1,
            blog: 2,
        },
        Scope::Site {
            network: 2,
            blog: 1,
        },
        Scope::Network { network: 1 },
        Scope::Network { network: 2 },
    ];
    for (i, a) in scopes.iter().enumerate() {
        let wrapped = ring.wrap(a, &data).unwrap();
        for (j, b) in scopes.iter().enumerate() {
            let got = ring.unwrap(b, &wrapped);
            if i == j {
                assert_eq!(got.unwrap().as_bytes(), data.as_bytes());
            } else {
                assert!(
                    matches!(got, Err(SecretsError::Tampered)),
                    "{a:?} under {b:?}"
                );
            }
        }
    }
}

#[test]
fn rotation_unwraps_previous_and_rewraps_current() {
    let scope = Scope::Site {
        network: 1,
        blog: 1,
    };
    let data = key(0x42);
    let old = keyring(keys(9, None));
    let wrapped = old.wrap(&scope, &data).unwrap();

    let rotating = keyring(keys(7, Some(9)));
    assert_eq!(
        rotating.unwrap(&scope, &wrapped).unwrap().as_bytes(),
        data.as_bytes()
    );
    let rewrapped = rotating.rewrap(&scope, &wrapped).unwrap();
    assert_eq!(rewrapped.key_id(), rotating.key_id());
    assert_ne!(rewrapped.key_id(), wrapped.key_id());

    let rotated = keyring(keys(7, None));
    assert!(matches!(
        rotated.unwrap(&scope, &wrapped),
        Err(SecretsError::KeyMismatch)
    ));
    assert_eq!(
        rotated.unwrap(&scope, &rewrapped).unwrap().as_bytes(),
        data.as_bytes()
    );
}

#[test]
fn config_rejects_unknown_storage_naming_the_variable() {
    assert_eq!(
        SecretsConfig::from_env(&env(&[])).unwrap().storage,
        StorageKind::Options
    );
    assert_eq!(
        SecretsConfig::from_env(&env(&[(STORAGE_ENV, "memory")]))
            .unwrap()
            .storage,
        StorageKind::Memory
    );
    match SecretsConfig::from_env(&env(&[(STORAGE_ENV, "redis")])) {
        Err(SecretsError::Invalid(m)) => assert!(m.contains(STORAGE_ENV), "{m}"),
        other => panic!("expected Invalid, got {other:?}"),
    }
    assert_eq!(
        SecretsConfig::from_env(&env(&[(STORAGE_ENV, "vault")]))
            .unwrap()
            .storage,
        StorageKind::Vault
    );
    assert_eq!(
        SecretsConfig::from_env(&env(&[("SPEEDYSPEC_SECRETS_KEYRING", "vault-transit")]))
            .unwrap()
            .keyring,
        KeyringKind::VaultTransit
    );
    assert!(matches!(
        SecretsConfig::from_env(&env(&[("SPEEDYSPEC_SECRETS_KEYRING", "kms")])),
        Err(SecretsError::Invalid(m)) if m.contains("SPEEDYSPEC_SECRETS_KEYRING")
    ));
}

#[test]
fn config_never_echoes_values() {
    const SENTINEL: &str = "sentinel-c0ffee-do-not-print";
    let dir = tempfile::tempdir().unwrap();
    let vars = [
        (KEY_ENV, SENTINEL),
        (KEY_PREVIOUS_ENV, SENTINEL),
        (STORAGE_ENV, SENTINEL),
        ("SPEEDYSPEC_SECRETS_KEYRING", SENTINEL),
        (KEY_GENERATE_ENV, SENTINEL),
    ];
    let mut messages = Vec::new();
    for (name, value) in vars {
        let one = [(name, value)];
        if let Err(e) = SecretsConfig::from_env(&env(&one)) {
            messages.push(format!("{e} {e:?}"));
        }
        if let Err(e) = resolve(&one, dir.path()) {
            messages.push(format!("{e} {e:?}"));
        }
    }
    assert_eq!(messages.len(), 5, "{messages:?}");
    assert!(
        messages.iter().all(|m| !m.contains(SENTINEL)),
        "{messages:?}"
    );

    // A resolved key never prints either.
    let got = resolve(&[(KEY_ENV, KEY_A)], dir.path()).unwrap();
    let shown = format!("{got:?}");
    let shown = format!("{shown} {:?}", keyring(got));
    assert!(!shown.contains(KEY_A) && !shown.contains("7, 7"), "{shown}");
}

#[test]
fn config_reads_key_generation() {
    assert_eq!(
        SecretsConfig::from_env(&env(&[])).unwrap().generate,
        KeyGeneration::IfMissing
    );
    assert_eq!(
        SecretsConfig::from_env(&env(&[(KEY_GENERATE_ENV, "if-missing")]))
            .unwrap()
            .generate,
        KeyGeneration::IfMissing
    );
    assert_eq!(
        SecretsConfig::from_env(&env(&[(KEY_GENERATE_ENV, "never")]))
            .unwrap()
            .generate,
        KeyGeneration::Never
    );
    assert!(matches!(
        SecretsConfig::from_env(&env(&[(KEY_GENERATE_ENV, "always")])),
        Err(SecretsError::Invalid(m)) if m.contains(KEY_GENERATE_ENV)
    ));
}

fn never() -> MasterKeySource {
    source().with_generation(KeyGeneration::Never)
}

#[test]
fn never_generates_nor_creates_the_key_directory() {
    let dir = tempfile::tempdir().unwrap();
    match never().resolve(&env(&[]), dir.path()) {
        Err(SecretsError::Unavailable(m)) => {
            assert!(m.contains(KEY_ENV) && m.contains(KEY_GENERATE_ENV), "{m}");
        }
        other => panic!("{other:?}"),
    }
    assert!(!dir.path().join("secrets").exists());
    // An empty key directory is no key either, and still nothing is written into it.
    std::fs::create_dir(dir.path().join("secrets")).unwrap();
    std::fs::set_permissions(
        dir.path().join("secrets"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    assert!(matches!(
        never().resolve(&env(&[]), dir.path()),
        Err(SecretsError::Unavailable(_))
    ));
    assert_eq!(
        std::fs::read_dir(dir.path().join("secrets"))
            .unwrap()
            .count(),
        0
    );
}

#[test]
fn never_reads_the_environment_or_an_existing_key_file() {
    let dir = tempfile::tempdir().unwrap();
    let got = never()
        .resolve(&env(&[(KEY_ENV, KEY_B)]), dir.path())
        .unwrap();
    assert_eq!(got.current.as_bytes(), &[9u8; 32]);
    assert!(got.generated.is_none() && !dir.path().join("secrets").exists());
    write_key_file(dir.path(), KEY_A);
    let got = never().resolve(&env(&[]), dir.path()).unwrap();
    assert_eq!(got.current.as_bytes(), &[7u8; 32]);
    assert!(got.generated.is_none());
}

#[test]
fn never_still_refuses_an_unsafe_key_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = write_key_file(dir.path(), KEY_A);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(
        never().resolve(&env(&[]), dir.path()),
        Err(SecretsError::Invalid(_))
    ));
}
