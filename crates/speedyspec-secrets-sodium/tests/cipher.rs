use speedyspec_secrets_contracts::{Cipher, DataKey, KeyDerivation, SecretsError};
use speedyspec_secrets_sodium::SodiumCipher;

fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn seal_open_round_trip() {
    let c = SodiumCipher::new();
    let key = c.random_key();
    let (nonce, ct) = c.seal(&key, b"aad", b"hunter2");
    assert_eq!(nonce.len(), 24);
    assert_eq!(ct.len(), 7 + 16);
    assert_eq!(&**c.open(&key, b"aad", &nonce, &ct).unwrap(), b"hunter2");
    let (nonce2, _) = c.seal(&key, b"aad", b"hunter2");
    assert_ne!(nonce, nonce2);
}

#[test]
fn flipped_byte_is_tampered() {
    let c = SodiumCipher::new();
    let key = c.random_key();
    let (nonce, ct) = c.seal(&key, b"aad", b"secret value");
    for i in 0..ct.len() {
        let mut bad = ct.clone();
        bad[i] ^= 1;
        assert!(matches!(
            c.open(&key, b"aad", &nonce, &bad),
            Err(SecretsError::Tampered)
        ));
    }
    for i in 0..nonce.len() {
        let mut bad = nonce.clone();
        bad[i] ^= 1;
        assert!(matches!(
            c.open(&key, b"aad", &bad, &ct),
            Err(SecretsError::Tampered)
        ));
    }
    assert!(matches!(
        c.open(&key, b"aad", &nonce, &ct[..5]),
        Err(SecretsError::Tampered)
    ));
    assert!(matches!(
        c.open(&key, b"aad", &nonce[..5], &ct),
        Err(SecretsError::Tampered)
    ));
}

#[test]
fn wrong_aad_is_tampered() {
    let c = SodiumCipher::new();
    let key = c.random_key();
    let (nonce, ct) = c.seal(&key, b"aad", b"x");
    assert!(matches!(
        c.open(&key, b"other", &nonce, &ct),
        Err(SecretsError::Tampered)
    ));
    let other = c.random_key();
    assert!(matches!(
        c.open(&other, b"aad", &nonce, &ct),
        Err(SecretsError::Tampered)
    ));
}

#[test]
fn derive_is_deterministic_and_distinct() {
    let c = SodiumCipher::new();
    let master = c.random_key();
    let a = c.derive(&master, 1, *b"scopeabc");
    assert_eq!(a.as_bytes(), c.derive(&master, 1, *b"scopeabc").as_bytes());
    assert_ne!(a.as_bytes(), c.derive(&master, 2, *b"scopeabc").as_bytes());
    assert_ne!(a.as_bytes(), c.derive(&master, 1, *b"scopeabd").as_bytes());
    let h = c.keyed_hash(&master, b"v");
    assert_eq!(h, c.keyed_hash(&master, b"v"));
    assert_ne!(h, c.keyed_hash(&master, b"w"));
    assert_ne!(h, c.keyed_hash(&a, b"v"));
}

/// draft-irtf-cfrg-xchacha-03, appendix A.3.1, the vector libsodium's own tests use.
#[test]
fn libsodium_vector() {
    let c = SodiumCipher::new();
    let key = DataKey::from_slice(&hex(
        "808182838485868788898a8b8c8d8e8f909192939495969798999a9b9c9d9e9f",
    ))
    .unwrap();
    let nonce = hex("404142434445464748494a4b4c4d4e4f5051525354555657");
    let aad = hex("50515253c0c1c2c3c4c5c6c7");
    let plaintext = b"Ladies and Gentlemen of the class of '99: If I could offer you only one tip for the future, sunscreen would be it.";
    let ct = hex(concat!(
        "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb",
        "731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452",
        "2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9",
        "21f9664c97637da9768812f615c68b13b52e",
        "c0875924c1c7987947deafd8780acf49"
    ));
    assert_eq!(&**c.open(&key, &aad, &nonce, &ct).unwrap(), &plaintext[..]);
}
