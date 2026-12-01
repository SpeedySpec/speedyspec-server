//! Where the local keyring's master key comes from: the environment, the key file, or a freshly generated key.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) falls back to a key derived from the site's salts.
//! SpeedySpec does not: the master key is dedicated to secrets and depends on nothing else in the site (no salts,
//! no `wp-config.php`, no auth keys), so regenerating salts or moving the site can't lock the secrets out.

use std::fmt;
use std::fs::{self, DirBuilder, File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets_contracts::{Cipher, DATA_KEY_LEN, DataKey, SecretsError, Zeroizing};

/// The current master key: 32 bytes, base64.
pub const KEY_ENV: &str = "SPEEDYSPEC_SECRETS_KEY";
/// The previous master key, set only during a rotation: 32 bytes, base64.
pub const KEY_PREVIOUS_ENV: &str = "SPEEDYSPEC_SECRETS_KEY_PREVIOUS";

/// The key file's directory under the site directory. It is never served.
const KEY_DIR: &str = "secrets";
/// The key file's name in [`KEY_DIR`].
const KEY_FILE: &str = "master.key";
/// The longest key file read: 44 base64 characters and some whitespace. A longer file is invalid.
const MAX_FILE_LEN: u64 = 128;
/// How many uniquely named temporary files generation tries before it gives up.
const TEMP_ATTEMPTS: u32 = 8;

/// The master keys the local keyring holds, and where a key was generated (for the boot log line).
pub struct ResolvedKeys {
    /// The key every write wraps with.
    pub current: DataKey,
    /// The key being rotated away from (`SPEEDYSPEC_SECRETS_KEY_PREVIOUS`); records wrapped with it still unwrap.
    pub previous: Option<DataKey>,
    /// The key file written when no key existed, or `None` when the key was read.
    pub generated: Option<PathBuf>,
}

impl fmt::Debug for ResolvedKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedKeys")
            .field("current", &"[redacted]")
            .field("previous", &self.previous.as_ref().map(|_| "[redacted]"))
            .field("generated", &self.generated)
            .finish()
    }
}

/// Resolves the master key in a fixed order: [`KEY_ENV`], then `{site_dir}/secrets/master.key`, then a generated
/// key written to that file.
///
/// Generation needs no coordination between replicas that share `site_dir`: each writes a complete, fsynced key to
/// its own temporary file and links it into place, which only one of them can do (the link is exclusive, like
/// `O_CREAT | O_EXCL`). The others find the file already there and read the winner's key. Replicas that don't share
/// `site_dir` must be given the key in the environment.
///
/// It uses the [`Cipher`] port only for its random keys. No error ever carries a key or an environment value.
pub struct MasterKeySource {
    cipher: Rc<dyn Cipher>,
}

impl MasterKeySource {
    pub fn new(cipher: Rc<dyn Cipher>) -> MasterKeySource {
        MasterKeySource { cipher }
    }

    /// The current key, the optional previous key, and the key file when one was generated.
    ///
    /// # Errors
    ///
    /// [`SecretsError::Invalid`] when a variable or the key file is not 32 bytes of base64 (naming the variable or
    /// the path), and [`SecretsError::Storage`] when the key file can't be read or written.
    pub fn resolve(
        &self,
        env: &dyn Fn(&str) -> Option<String>,
        site_dir: &Path,
    ) -> Result<ResolvedKeys, SecretsError> {
        let previous = env_key(env, KEY_PREVIOUS_ENV)?;
        if let Some(current) = env_key(env, KEY_ENV)? {
            return Ok(ResolvedKeys {
                current,
                previous,
                generated: None,
            });
        }
        let dir = site_dir.join(KEY_DIR);
        let path = dir.join(KEY_FILE);
        match read_key_file(&path)? {
            Some(current) => Ok(ResolvedKeys {
                current,
                previous,
                generated: None,
            }),
            None => {
                let (current, generated) = self.generate(&dir, &path)?;
                Ok(ResolvedKeys {
                    current,
                    previous,
                    generated,
                })
            }
        }
    }

    /// Writes a fresh key to `path`, or reads the key a concurrent writer put there first.
    fn generate(
        &self,
        dir: &Path,
        path: &Path,
    ) -> Result<(DataKey, Option<PathBuf>), SecretsError> {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| io_error("create the key directory", dir, &e))?;

        let key = self.cipher.random_key();
        let mut encoded = Zeroizing::new(String::with_capacity(64));
        STANDARD.encode_string(key.as_bytes(), &mut encoded);
        encoded.push('\n');

        let (temp, mut file) = create_temp(dir, path)?;
        let written = file
            .write_all(encoded.as_bytes())
            .and_then(|()| file.sync_all());
        drop(file);
        if let Err(e) = written {
            let _ = fs::remove_file(&temp);
            return Err(io_error("write the key file", path, &e));
        }

        // Linking is exclusive: exactly one replica's complete key becomes the key file.
        let linked = fs::hard_link(&temp, path);
        let _ = fs::remove_file(&temp);
        match linked {
            Ok(()) => {
                sync_dir(dir)?;
                Ok((key, Some(path.to_path_buf())))
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let _ = sync_dir(dir);
                match read_key_file(path)? {
                    Some(key) => Ok((key, None)),
                    None => Err(SecretsError::Storage(format!(
                        "the key file {} disappeared while it was being created",
                        path.display()
                    ))),
                }
            }
            Err(e) => Err(io_error("create the key file", path, &e)),
        }
    }
}

/// Creates a new, uniquely named file beside `path`, mode 0600, with `O_CREAT | O_EXCL`.
fn create_temp(dir: &Path, path: &Path) -> Result<(PathBuf, File), SecretsError> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mut last = None;
    for _ in 0..TEMP_ATTEMPTS {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = dir.join(format!(
            ".{KEY_FILE}.{}.{nanos}.{n}.tmp",
            std::process::id()
        ));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temp)
        {
            Ok(file) => return Ok((temp, file)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(io_error("create the key file", path, &e)),
        }
    }
    let e = last.unwrap_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists));
    Err(io_error("create the key file", path, &e))
}

/// Fsyncs a directory, so a file created in it survives a crash.
fn sync_dir(dir: &Path) -> Result<(), SecretsError> {
    File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| io_error("sync the key directory", dir, &e))
}

/// The key in variable `name`, `None` when it is unset.
fn env_key(
    env: &dyn Fn(&str) -> Option<String>,
    name: &str,
) -> Result<Option<DataKey>, SecretsError> {
    let Some(value) = env(name).map(Zeroizing::new) else {
        return Ok(None);
    };
    decode(value.as_bytes())
        .map(Some)
        .ok_or_else(|| SecretsError::Invalid(format!("{name} must be 32 bytes of base64")))
}

/// The key in the key file, `None` when there is no file.
fn read_key_file(path: &Path) -> Result<Option<DataKey>, SecretsError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_error("read the key file", path, &e)),
    };
    // Reserved up front, so reading never reallocates and leaves a copy of the key behind.
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_FILE_LEN as usize + 1));
    file.take(MAX_FILE_LEN + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| io_error("read the key file", path, &e))?;
    let invalid = || {
        SecretsError::Invalid(format!(
            "the key file {} must hold 32 bytes of base64",
            path.display()
        ))
    };
    if bytes.len() as u64 > MAX_FILE_LEN {
        return Err(invalid());
    }
    decode(&bytes).map(Some).ok_or_else(invalid)
}

/// 32 bytes from base64, ignoring surrounding whitespace; `None` for anything else.
fn decode(encoded: &[u8]) -> Option<DataKey> {
    let encoded = encoded.trim_ascii();
    let mut out = Zeroizing::new([0u8; MAX_FILE_LEN as usize]);
    let len = STANDARD.decode_slice(encoded, out.as_mut_slice()).ok()?;
    if len != DATA_KEY_LEN {
        return None;
    }
    let mut key = Zeroizing::new([0u8; DATA_KEY_LEN]);
    key.copy_from_slice(out.get(..DATA_KEY_LEN)?);
    Some(DataKey::from_bytes(key))
}

/// A storage error naming what failed and where, never what the file holds.
fn io_error(what: &str, path: &Path, e: &io::Error) -> SecretsError {
    SecretsError::Storage(format!("could not {what} {}: {}", path.display(), e.kind()))
}
