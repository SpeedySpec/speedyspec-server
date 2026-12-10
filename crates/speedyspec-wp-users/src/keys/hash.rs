//! `wp_hash( $data, $scheme, $algo )` (pluggable.php L2730-L2746, WordPress 7.2-RC2), and `hash_hmac()`: a Rust fast
//! path for `md5`, `sha1` and `sha256`, with the [`HashHmac`](speedyspec_wp_users_contracts::HashHmac) port (PHP's
//! own) for every other algorithm.

use hmac::{EagerHash, Hmac, KeyInit, Mac};
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_wp_users_contracts::UserError;

use super::KeyPorts;
use crate::php::{hv, pv, sprintf};

/// `wp_hash()`'s message for an algorithm `hash_hmac_algos()` doesn't list.
const UNSUPPORTED: &str = "Unsupported hashing algorithm: %1$s. Supported algorithms are: %2$s";

/// `wp_hash( $data, $scheme, $algo )`: `hash_hmac( $algo, $data, wp_salt( $scheme ) )`, with `wp_salt()` through
/// its port. An `$algo` that isn't strictly in `hash_hmac_algos()` throws RC2's `InvalidArgumentException`.
pub fn hash(
    data: &PhpValue,
    scheme: &PhpValue,
    algo: &PhpValue,
    ports: &KeyPorts,
) -> Result<PhpValue, UserError> {
    // $salt = wp_salt( $scheme );
    let salt = ports.salt.wp_salt(&hv(scheme))?;

    // in_array( $algo, hash_hmac_algos(), true )
    let supported = ports.hmac.algos()?;
    let name = match algo {
        PhpValue::Str(name) if supported.contains(name) => name,
        _ => {
            // sprintf( __( … ), $algo, implode( ', ', hash_hmac_algos() ) )
            let format = ports.translator.translate(UNSUPPORTED, None)?;
            let listed = ports.hmac.algos()?.join(b", ".as_slice());
            let message = sprintf(format.as_bytes(), &[&to_php_string(algo), &listed])?;
            return Err(UserError::Thrown {
                class: "InvalidArgumentException".into(),
                message: String::from_utf8_lossy(&message).into_owned(),
            });
        }
    };

    // hash_hmac( $algo, $data, $salt )
    let key = pv(&salt).ok_or_else(|| {
        UserError::Type(
            "hash_hmac(): Argument #3 ($key) must be of type string, object given".into(),
        )
    })?;
    if let (PhpValue::Str(data), PhpValue::Str(key)) = (data, &key)
        && let Some(hex) = hmac_hex(name, data, key)
    {
        return Ok(PhpValue::Str(hex.into_bytes()));
    }
    // Another algorithm, or an argument PHP converts (with its notices) before it hashes.
    ports.hmac.hmac(name, data, &key)
}

/// `hash_hmac( $algo, $data, $key )` as lowercase hex for `md5`, `sha1` and `sha256`, byte for byte as PHP
/// computes it; `None` for any other name (PHP's names are case-sensitive here).
pub fn hmac_hex(algo: &[u8], data: &[u8], key: &[u8]) -> Option<String> {
    let mac = match algo {
        b"md5" => mac::<md5::Md5>(data, key),
        b"sha1" => mac::<sha1::Sha1>(data, key),
        b"sha256" => mac::<sha2::Sha256>(data, key),
        _ => return None,
    };
    Some(mac.iter().map(|b| format!("{b:02x}")).collect())
}

fn mac<D: EagerHash>(data: &[u8], key: &[u8]) -> Vec<u8>
where
    Hmac<D>: KeyInit + Mac,
{
    let mut mac =
        <Hmac<D> as KeyInit>::new_from_slice(key).expect("HMAC takes a key of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}
