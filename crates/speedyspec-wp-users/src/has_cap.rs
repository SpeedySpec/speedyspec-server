//! `WP_User::has_cap()`'s Specification (class-wp-user.php L793-L840, WordPress 7.2-RC2).
//!
//! The mapped capabilities are a conjunction the user's capabilities must satisfy. The steps around the
//! `user_has_cap` filter are pure; the caller runs the filter between them.

use speedyspec_php_serialize::semantics::{is_empty, to_array};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users_contracts::UserError;

use crate::php::{contains_str, hv, list};
use crate::values::{entry, key_of, set, unset};

/// Where `has_cap()` stands after mapping: answered, or ready for `user_has_cap`.
#[derive(Debug, Clone, PartialEq)]
pub enum HasCapStart {
    /// A multisite super admin: true unless the mapping refused (`do_not_allow`), with no filter.
    Answer(bool),
    /// Run `user_has_cap( $allcaps, $caps, $args, $user )` with these `caps` and `args`, then [`has_cap_finish`].
    Filter {
        /// The mapped capabilities.
        caps: PhpValue,
        /// `array_merge( array( $cap, $user_id ), $args )`.
        args: HookValue,
    },
}

/// `has_cap()` from the mapped capabilities: `super_admin` is `is_multisite() && is_super_admin( $user_id )`. For a
/// super admin, mapped capabilities that aren't an array are WordPress's `in_array()` `TypeError`, never a grant.
pub fn has_cap_start(
    mapped: PhpValue,
    cap: &PhpValue,
    user_id: i64,
    args: &[HookValue],
    super_admin: bool,
) -> Result<HasCapStart, UserError> {
    if super_admin {
        if !matches!(mapped, PhpValue::Array(_)) {
            return Err(UserError::Type(
                "in_array(): Argument #2 ($haystack) must be of type array".into(),
            ));
        }
        return Ok(HasCapStart::Answer(!contains_str(&mapped, b"do_not_allow")));
    }
    let mut all = vec![hv(cap), HookValue::Int(user_id)];
    all.extend(args.iter().cloned());
    Ok(HasCapStart::Filter {
        caps: mapped,
        args: list(all),
    })
}

/// `has_cap()` after the filter: everyone may `exist`, nobody may `do_not_allow`, and every mapped capability must
/// be granted (not `empty()`).
pub fn has_cap_finish(filtered: PhpValue, mapped: &PhpValue) -> bool {
    let mut capabilities = match filtered {
        PhpValue::Array(_) => filtered,
        _ => PhpValue::Array(Vec::new()),
    };
    set(
        &mut capabilities,
        PhpKey::Str(b"exist".to_vec()),
        PhpValue::Bool(true),
    );
    unset(&mut capabilities, &PhpKey::Str(b"do_not_allow".to_vec()));
    to_array(mapped.clone())
        .iter()
        .all(|(_, cap)| entry(&capabilities, &key_of(cap)).is_some_and(|v| !is_empty(v)))
}
