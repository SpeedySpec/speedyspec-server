//! The keys WordPress generates: `wp_generate_password( 64, true, true )` (pluggable.php L2975-L3000) without the
//! `random_password` filter, from the operating system's random source.

use speedyspec_secrets_contracts::Zeroizing;
use speedyspec_wp_users_contracts::{Redacted, UserError};

/// The 92 characters of `wp_generate_password( $length, true, true )`, in RC2's order: the letters and digits,
/// then `$special_chars`, then `$extra_special_chars`.
pub const PASSWORD_CHARS: &[u8] =
    b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_ []{}<>~`+=,.;:/?|";

/// The largest multiple of the alphabet's size that fits a byte: a byte at or above it is drawn again, so every
/// character is equally likely (rejection sampling).
const LIMIT: u8 = (256 / PASSWORD_CHARS.len() * PASSWORD_CHARS.len()) as u8;

/// `len` characters of [`PASSWORD_CHARS`], each drawn uniformly from `getrandom`.
pub(crate) fn generate_bytes(len: usize) -> Result<Zeroizing<Vec<u8>>, UserError> {
    let mut key = Zeroizing::new(Vec::with_capacity(len));
    let mut pool = Zeroizing::new([0u8; 64]);
    while key.len() < len {
        getrandom::fill(pool.as_mut())
            .map_err(|e| UserError::Secrets(format!("the system random source failed: {e}")))?;
        for &byte in pool.iter() {
            if key.len() == len {
                break;
            }
            if byte < LIMIT {
                key.push(PASSWORD_CHARS[usize::from(byte) % PASSWORD_CHARS.len()]);
            }
        }
    }
    Ok(key)
}

/// A new key of `len` characters, as `wp_generate_password( $len, true, true )` draws it (with no
/// `random_password` filter, a documented break): [`UserError::Secrets`] when the random source fails.
pub fn generate_key(len: usize) -> Result<Redacted, UserError> {
    Ok(Redacted::new(generate_bytes(len)?.to_vec()))
}
