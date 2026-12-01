//! The local keyring: data keys wrapped under a dedicated master key the server holds.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) encrypts with a key from its configuration, falling
//! back to the site's salts. SpeedySpec wraps a fresh data key per write under a master key that depends on nothing
//! else in the site ([`MasterKeySource`](crate::MasterKeySource)), with a per-site subkey, a network subkey, and a
//! previous key kept for rotation.

use std::fmt;
use std::rc::Rc;

use speedyspec_secrets_contracts::{
    Cipher, DataKey, KeyDerivation, Keyring, Scope, SecretsError, WrappedKey, Zeroizing,
};

use crate::ResolvedKeys;

/// [`LocalKeyring::id`].
pub const LOCAL_KEYRING_ID: &str = "local";

const KEY_ID_LABEL: &[u8] = b"speedyspec-secrets-key-id";
const SITE_NETWORK_CONTEXT: [u8; 8] = *b"sitenet\0";
const SITE_CONTEXT: [u8; 8] = *b"secrets\0";
const NETWORK_CONTEXT: [u8; 8] = *b"netsecr\0";
const FINGERPRINT_CONTEXT: [u8; 8] = *b"fingerpr";

/// One master key and the id records name it by.
struct MasterKey {
    key: DataKey,
    id: String,
}

impl MasterKey {
    fn new(key: DataKey, kdf: &dyn KeyDerivation) -> MasterKey {
        let hash = kdf.keyed_hash(&key, KEY_ID_LABEL);
        MasterKey {
            id: hex(hash.get(..8).unwrap_or_default()),
            key,
        }
    }
}

/// The [`Keyring`] Strategy over a local master key, with the previous key during a rotation.
///
/// - A record names its master key by `key_id`: the hex of the first 8 bytes of
///   `keyed_hash(master, "speedyspec-secrets-key-id")`. Unwrapping picks the current or the previous key by it.
/// - Each scope wraps with its own subkey: `derive(derive(master, network, "sitenet\0"), blog, "secrets\0")` for a
///   site, and `derive(master, network, "netsecr\0")` for a network. A key that derives others (the master, a
///   network's site key) never encrypts anything itself. The scope's label is the associated data too, so a key
///   wrapped for one scope never unwraps under another.
/// - Fingerprints are keyed hashes under `derive(master, 0, "fingerpr")`, over the scope's label and the value.
///
/// The wrapped bytes are the nonce's length (one byte), the nonce, and the ciphertext.
pub struct LocalKeyring {
    current: MasterKey,
    previous: Option<MasterKey>,
    cipher: Rc<dyn Cipher>,
    kdf: Rc<dyn KeyDerivation>,
}

impl LocalKeyring {
    /// Holds `keys`; a previous key equal to the current one is dropped.
    pub fn new(
        keys: ResolvedKeys,
        cipher: Rc<dyn Cipher>,
        kdf: Rc<dyn KeyDerivation>,
    ) -> LocalKeyring {
        let current = MasterKey::new(keys.current, kdf.as_ref());
        let previous = keys
            .previous
            .map(|k| MasterKey::new(k, kdf.as_ref()))
            .filter(|p| p.id != current.id);
        LocalKeyring {
            current,
            previous,
            cipher,
            kdf,
        }
    }

    /// The current master key's id, as wrapped keys name it.
    pub fn key_id(&self) -> &str {
        &self.current.id
    }

    /// The subkey `scope` wraps with.
    fn wrapping_key(&self, master: &DataKey, scope: &Scope) -> DataKey {
        match *scope {
            Scope::Site { network, blog } => {
                let sites = self.kdf.derive(master, network, SITE_NETWORK_CONTEXT);
                self.kdf.derive(&sites, blog, SITE_CONTEXT)
            }
            Scope::Network { network } => self.kdf.derive(master, network, NETWORK_CONTEXT),
        }
    }

    /// The master key `wrapped` names, refused as [`SecretsError::KeyMismatch`] when it isn't this keyring's.
    fn master_for(&self, wrapped: &WrappedKey) -> Result<&MasterKey, SecretsError> {
        if wrapped.keyring() != LOCAL_KEYRING_ID {
            return Err(SecretsError::KeyMismatch);
        }
        std::iter::once(&self.current)
            .chain(self.previous.as_ref())
            .find(|m| m.id == wrapped.key_id())
            .ok_or(SecretsError::KeyMismatch)
    }
}

impl fmt::Debug for LocalKeyring {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LocalKeyring")
            .field("key_id", &self.current.id)
            .field("previous_key_id", &self.previous.as_ref().map(|p| &p.id))
            .finish_non_exhaustive()
    }
}

impl Keyring for LocalKeyring {
    fn id(&self) -> &str {
        LOCAL_KEYRING_ID
    }

    fn wrap(&self, scope: &Scope, key: &DataKey) -> Result<WrappedKey, SecretsError> {
        let wrapping = self.wrapping_key(&self.current.key, scope);
        let label = scope.aad_label();
        let (nonce, ciphertext) = self
            .cipher
            .seal(&wrapping, label.as_bytes(), key.as_bytes());
        let nonce_len = u8::try_from(nonce.len())
            .map_err(|_| SecretsError::Invalid("the cipher's nonce is too long".to_owned()))?;
        let mut bytes = Vec::with_capacity(1 + nonce.len() + ciphertext.len());
        bytes.push(nonce_len);
        bytes.extend_from_slice(&nonce);
        bytes.extend_from_slice(&ciphertext);
        Ok(WrappedKey::new(
            LOCAL_KEYRING_ID,
            self.current.id.clone(),
            bytes,
        ))
    }

    fn unwrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<DataKey, SecretsError> {
        let master = self.master_for(wrapped)?;
        let (nonce_len, rest) = wrapped
            .bytes()
            .split_first()
            .ok_or(SecretsError::Tampered)?;
        let (nonce, ciphertext) = rest
            .split_at_checked(usize::from(*nonce_len))
            .ok_or(SecretsError::Tampered)?;
        let wrapping = self.wrapping_key(&master.key, scope);
        let label = scope.aad_label();
        let opened = self
            .cipher
            .open(&wrapping, label.as_bytes(), nonce, ciphertext)?;
        DataKey::from_slice(&opened).map_err(|_| SecretsError::Tampered)
    }

    fn rewrap(&self, scope: &Scope, wrapped: &WrappedKey) -> Result<WrappedKey, SecretsError> {
        let key = self.unwrap(scope, wrapped)?;
        self.wrap(scope, &key)
    }

    fn fingerprint(&self, scope: &Scope, value: &[u8]) -> Result<String, SecretsError> {
        let subkey = self.kdf.derive(&self.current.key, 0, FINGERPRINT_CONTEXT);
        let label = scope.aad_label();
        // The value is a plaintext: its copy is zeroized on drop.
        let mut input = Zeroizing::new(Vec::with_capacity(label.len() + 1 + value.len()));
        input.extend_from_slice(label.as_bytes());
        input.push(0);
        input.extend_from_slice(value);
        let hash = self.kdf.keyed_hash(&subkey, &input);
        Ok(hex(hash.get(..8).unwrap_or_default()))
    }
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use speedyspec_secrets_contracts::{DataKey, Scope};
    use speedyspec_secrets_sodium::SodiumCipher;

    use super::LocalKeyring;
    use crate::ResolvedKeys;

    fn keyring() -> LocalKeyring {
        let cipher = Rc::new(SodiumCipher::new());
        let keys = ResolvedKeys {
            current: DataKey::from_slice(&[7; 32]).unwrap(),
            previous: None,
            generated: None,
        };
        LocalKeyring::new(keys, cipher.clone(), cipher)
    }

    fn wrapping_key(ring: &LocalKeyring, scope: &Scope) -> [u8; 32] {
        *ring.wrapping_key(&ring.current.key, scope).as_bytes()
    }

    #[test]
    fn site_subkeys_differ_across_networks() {
        let ring = keyring();
        let one = wrapping_key(
            &ring,
            &Scope::Site {
                network: 1,
                blog: 2,
            },
        );
        let two = wrapping_key(
            &ring,
            &Scope::Site {
                network: 2,
                blog: 2,
            },
        );
        assert_ne!(one, two);
        assert_eq!(
            one,
            wrapping_key(
                &ring,
                &Scope::Site {
                    network: 1,
                    blog: 2
                }
            )
        );
    }

    #[test]
    fn scopes_get_distinct_wrapping_keys() {
        let ring = keyring();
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
        let keys: Vec<[u8; 32]> = scopes.iter().map(|s| wrapping_key(&ring, s)).collect();
        for (i, a) in keys.iter().enumerate() {
            assert_ne!(
                a,
                ring.current.key.as_bytes(),
                "{:?} is the master",
                scopes[i]
            );
            for (j, b) in keys.iter().enumerate() {
                assert!(
                    i == j || a != b,
                    "{:?} and {:?} share a key",
                    scopes[i],
                    scopes[j]
                );
            }
        }
    }
}
