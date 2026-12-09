//! Where the local keyring's master key comes from: the environment, the key file, or a freshly generated key.
//!
//! The [proposal](https://make.wordpress.org/core/2026/08/25/proposal-a-secrets-api-for-wordpress-7-2/)
//! ([Trac #66187](https://core.trac.wordpress.org/ticket/66187)) falls back to a key derived from the site's salts.
//! SpeedySpec does not: the master key is dedicated to secrets and depends on nothing else in the site (no salts,
//! no `wp-config.php`, no auth keys), so regenerating salts or moving the site can't lock the secrets out.

use std::fmt;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use speedyspec_secrets_contracts::{Cipher, DATA_KEY_LEN, DataKey, SecretsError, Zeroizing};

use crate::config::{KEY_GENERATE_ENV, KeyGeneration};

/// The current master key: 32 bytes, base64.
pub const KEY_ENV: &str = "SPEEDYSPEC_SECRETS_KEY";
/// The previous master key, set only during a rotation: 32 bytes, base64.
pub const KEY_PREVIOUS_ENV: &str = "SPEEDYSPEC_SECRETS_KEY_PREVIOUS";

/// The key file's directory under the site directory. It is never served.
const KEY_DIR: &str = "secrets";
/// The key file's name in [`KEY_DIR`].
const KEY_FILE: &str = "master.key";
/// The longest key file read: 44 base64 characters and some whitespace. A longer file is invalid.
const MAX_FILE_LEN: usize = 128;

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
/// key written to that file. An empty variable counts as unset. With [`KeyGeneration::Never`]
/// ([`MasterKeySource::with_generation`]) the last step is skipped: no key directory or file is ever created, and
/// having no key is [`SecretsError::Unavailable`].
///
/// ## The key file
///
/// - **Unix only.** On any other host the key file is refused, and the key must come from [`KEY_ENV`].
/// - **Checked before it's trusted.** `secrets/` must be a real directory (not a symlink) with no group or other
///   write; one this source creates is mode 0700. `master.key` is opened with `O_NOFOLLOW` and must be a regular
///   file owned by the process's user with no group or other bits. Anything else is [`SecretsError::Invalid`],
///   naming the path and the reason, never the contents.
/// - **Generated without coordination.** Replicas sharing `site_dir` each write a complete, fsynced key to their own
///   temporary file (an unpredictable name, mode 0600, `O_CREAT | O_EXCL`) and hard-link it to `master.key`. The
///   link is exclusive, so exactly one wins; the others get `EEXIST` and read the winner's key. The file, `secrets/`
///   and `site_dir` are fsynced. Temporary files left by a crash are removed after 60 seconds.
/// - **Needs hard links.** Filesystems without them (SMB/CIFS, Azure Files) can't hold the key file: give the key
///   in [`KEY_ENV`] there. On NFSv3 a retransmitted `link` can report `EEXIST` although this replica's link
///   succeeded; the file it then reads holds its own key, so every replica still ends up with one shared key.
/// - Replicas that don't share `site_dir` must be given the key in the environment.
///
/// It uses the [`Cipher`] port only for random bytes. No error ever carries a key or an environment value.
pub struct MasterKeySource {
    cipher: Rc<dyn Cipher>,
    generation: KeyGeneration,
}

impl MasterKeySource {
    /// A source that generates the key file when no key exists ([`KeyGeneration::IfMissing`]).
    pub fn new(cipher: Rc<dyn Cipher>) -> MasterKeySource {
        MasterKeySource {
            cipher,
            generation: KeyGeneration::IfMissing,
        }
    }

    /// Whether a missing key may be generated (`SecretsConfig::generate`).
    #[must_use]
    pub fn with_generation(mut self, generation: KeyGeneration) -> MasterKeySource {
        self.generation = generation;
        self
    }

    /// The current key, the optional previous key, and the key file when one was generated.
    ///
    /// # Errors
    ///
    /// [`SecretsError::Invalid`] when a variable or the key file is not 32 bytes of base64, or the key file or its
    /// directory is unsafe (naming the variable or the path), [`SecretsError::Storage`] when the key file can't
    /// be read or written, and [`SecretsError::Unavailable`] when there is no key and none may be generated.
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
        let (current, generated) = match self.generation {
            KeyGeneration::Never => match self.existing_key_file(site_dir)? {
                Some(current) => (current, None),
                None => {
                    return Err(SecretsError::Unavailable(format!(
                        "no master key: set {KEY_ENV}, or provision {}; {KEY_GENERATE_ENV} is never",
                        site_dir.join(KEY_DIR).join(KEY_FILE).display()
                    )));
                }
            },
            _ => self.key_file(site_dir)?,
        };
        Ok(ResolvedKeys {
            current,
            previous,
            generated,
        })
    }

    #[cfg(unix)]
    fn key_file(&self, site_dir: &Path) -> Result<(DataKey, Option<PathBuf>), SecretsError> {
        unix::from_file(self.cipher.as_ref(), site_dir)
    }

    #[cfg(unix)]
    fn existing_key_file(&self, site_dir: &Path) -> Result<Option<DataKey>, SecretsError> {
        unix::existing(site_dir)
    }

    #[cfg(not(unix))]
    fn existing_key_file(&self, _site_dir: &Path) -> Result<Option<DataKey>, SecretsError> {
        Ok(None)
    }

    #[cfg(not(unix))]
    fn key_file(&self, _site_dir: &Path) -> Result<(DataKey, Option<PathBuf>), SecretsError> {
        let _ = &self.cipher;
        Err(SecretsError::Invalid(format!(
            "the key file needs a unix host; set {KEY_ENV}"
        )))
    }
}

/// The key in variable `name`, `None` when it is unset or empty.
fn env_key(
    env: &dyn Fn(&str) -> Option<String>,
    name: &str,
) -> Result<Option<DataKey>, SecretsError> {
    let Some(value) = env(name).map(Zeroizing::new) else {
        return Ok(None);
    };
    if value.is_empty() {
        return Ok(None);
    }
    decode(value.as_bytes())
        .map(Some)
        .ok_or_else(|| SecretsError::Invalid(format!("{name} must be 32 bytes of base64")))
}

/// 32 bytes from base64, ignoring surrounding whitespace; `None` for anything else. Decodes into a zeroizing heap
/// buffer and copies from it straight into the key's box, with no copy on the stack.
fn decode(encoded: &[u8]) -> Option<DataKey> {
    let encoded = encoded.trim_ascii();
    let mut out = Zeroizing::new(vec![0u8; MAX_FILE_LEN]);
    let len = STANDARD.decode_slice(encoded, out.as_mut_slice()).ok()?;
    if len != DATA_KEY_LEN {
        return None;
    }
    DataKey::from_slice(out.get(..DATA_KEY_LEN)?).ok()
}

#[cfg(unix)]
mod unix {
    use std::fs::{self, DirBuilder, File, Metadata, OpenOptions};
    use std::io::{self, Read, Write};
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use speedyspec_secrets_contracts::{Cipher, DataKey, SecretsError, Zeroizing};

    use super::{KEY_DIR, KEY_FILE, MAX_FILE_LEN, decode};

    /// How many temporary names generation tries before it gives up.
    const TEMP_ATTEMPTS: u32 = 8;
    /// How old a leftover temporary file must be before it is removed.
    const STALE_TEMP: Duration = Duration::from_secs(60);
    /// Temporary files are `.master.key.{random}.{pid}.tmp`.
    const TEMP_PREFIX: &str = ".master.key.";
    const TEMP_SUFFIX: &str = ".tmp";

    pub(super) fn from_file(
        cipher: &dyn Cipher,
        site_dir: &Path,
    ) -> Result<(DataKey, Option<PathBuf>), SecretsError> {
        let dir = site_dir.join(KEY_DIR);
        let path = dir.join(KEY_FILE);
        if check_dir(&dir)? {
            remove_stale_temps(&dir);
            if let Some(key) = read_key_file(&path)? {
                return Ok((key, None));
            }
        } else {
            create_dir(site_dir, &dir)?;
        }
        generate(cipher, &dir, &path)
    }

    /// The key in an existing, safe key file; `None` when there is none. Creates nothing.
    pub(super) fn existing(site_dir: &Path) -> Result<Option<DataKey>, SecretsError> {
        let dir = site_dir.join(KEY_DIR);
        if !check_dir(&dir)? {
            return Ok(None);
        }
        read_key_file(&dir.join(KEY_FILE))
    }

    /// `true` when `secrets/` exists and is safe, `false` when it doesn't exist.
    fn check_dir(dir: &Path) -> Result<bool, SecretsError> {
        let meta = match fs::symlink_metadata(dir) {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(io_error("inspect the key directory", dir, &e)),
        };
        if meta.file_type().is_symlink() {
            return Err(refused(dir, "is a symlink"));
        }
        if !meta.is_dir() {
            return Err(refused(dir, "is not a directory"));
        }
        if meta.mode() & 0o022 != 0 {
            return Err(refused(dir, "mode allows group or other write"));
        }
        Ok(true)
    }

    /// Creates `secrets/` mode 0700 (whatever the umask), then fsyncs `site_dir` so it survives a crash. A
    /// concurrent creator is fine, as long as what it made passes the checks.
    fn create_dir(site_dir: &Path, dir: &Path) -> Result<(), SecretsError> {
        fs::create_dir_all(site_dir)
            .map_err(|e| io_error("create the site directory", site_dir, &e))?;
        match DirBuilder::new().mode(0o700).create(dir) {
            Ok(()) => {
                fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
                    .map_err(|e| io_error("set the mode of", dir, &e))?;
                sync_dir(site_dir)?;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io_error("create the key directory", dir, &e)),
        }
        if check_dir(dir)? {
            Ok(())
        } else {
            Err(SecretsError::Storage(format!(
                "the key directory {} disappeared while it was being created",
                dir.display()
            )))
        }
    }

    /// Writes a fresh key to `path`, or reads the key a concurrent writer put there first.
    fn generate(
        cipher: &dyn Cipher,
        dir: &Path,
        path: &Path,
    ) -> Result<(DataKey, Option<PathBuf>), SecretsError> {
        let key = cipher.random_key();
        let mut encoded = Zeroizing::new(String::with_capacity(64));
        STANDARD.encode_string(key.as_bytes(), &mut encoded);
        encoded.push('\n');

        let (temp, mut file) = create_temp(cipher, dir, path)?;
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

    /// Creates a new file beside `path` with an unpredictable name (random hex and the pid), mode 0600, with
    /// `O_CREAT | O_EXCL | O_NOFOLLOW`.
    fn create_temp(
        cipher: &dyn Cipher,
        dir: &Path,
        path: &Path,
    ) -> Result<(PathBuf, File), SecretsError> {
        let mut last = None;
        for _ in 0..TEMP_ATTEMPTS {
            let random = cipher.random_key();
            let tag = hex(random.as_bytes().get(..16).unwrap_or_default());
            let temp = dir.join(format!(
                "{TEMP_PREFIX}{tag}.{}{TEMP_SUFFIX}",
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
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

    /// Removes temporary files a crashed generation left behind, once they are older than [`STALE_TEMP`]. Best
    /// effort: a file it can't inspect or remove is left alone.
    fn remove_stale_temps(dir: &Path) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let now = SystemTime::now();
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            if !(name.starts_with(TEMP_PREFIX) && name.ends_with(TEMP_SUFFIX)) {
                continue;
            }
            let stale = entry
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|modified| now.duration_since(modified).ok())
                .is_some_and(|age| age > STALE_TEMP);
            if stale {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Fsyncs a directory, so a file created in it survives a crash.
    fn sync_dir(dir: &Path) -> Result<(), SecretsError> {
        File::open(dir)
            .and_then(|d| d.sync_all())
            .map_err(|e| io_error("sync the directory", dir, &e))
    }

    /// The key in the key file, `None` when there is no file.
    fn read_key_file(path: &Path) -> Result<Option<DataKey>, SecretsError> {
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) if e.raw_os_error() == Some(libc::ELOOP) => {
                return Err(refused(path, "is a symlink"));
            }
            Err(e) => return Err(io_error("read the key file", path, &e)),
        };
        let meta = file
            .metadata()
            .map_err(|e| io_error("inspect the key file", path, &e))?;
        check_key_file(path, &meta)?;

        // Reserved up front, so reading never reallocates and leaves a copy of the key behind.
        let mut bytes = Zeroizing::new(Vec::with_capacity(MAX_FILE_LEN + 1));
        file.take(MAX_FILE_LEN as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| io_error("read the key file", path, &e))?;
        let invalid = || refused(path, "must hold 32 bytes of base64");
        if bytes.len() > MAX_FILE_LEN {
            return Err(invalid());
        }
        decode(&bytes).map(Some).ok_or_else(invalid)
    }

    /// A regular file, owned by the process's user, with no group or other bits.
    fn check_key_file(path: &Path, meta: &Metadata) -> Result<(), SecretsError> {
        if !meta.is_file() {
            return Err(refused(path, "is not a regular file"));
        }
        if meta.uid() != effective_uid() {
            return Err(refused(path, "is not owned by this process's user"));
        }
        if meta.mode() & 0o077 != 0 {
            return Err(refused(path, "mode allows group or other access"));
        }
        Ok(())
    }

    fn effective_uid() -> u32 {
        // SAFETY: geteuid takes no arguments, cannot fail and touches no memory of ours.
        unsafe { libc::geteuid() }
    }

    /// Refuses `path`, saying why, never what it holds.
    fn refused(path: &Path, reason: &str) -> SecretsError {
        SecretsError::Invalid(format!("refusing {}: it {reason}", path.display()))
    }

    /// A storage error naming what failed and where, never what the file holds.
    fn io_error(what: &str, path: &Path, e: &io::Error) -> SecretsError {
        SecretsError::Storage(format!("could not {what} {}: {}", path.display(), e.kind()))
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
}
