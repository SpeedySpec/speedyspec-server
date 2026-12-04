//! The `user_has_cap` defaults (capabilities.php L1309-L1376, WordPress 7.2-RC2).

use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{get, is_empty};

use crate::php::skey;
use crate::values::set;

fn granted(allcaps: &PhpValue, cap: &str) -> bool {
    match allcaps {
        PhpValue::Array(items) => get(items, cap).is_some_and(|v| !is_empty(v)),
        _ => false,
    }
}

/// `wp_maybe_grant_install_languages_cap()`: `install_languages` for anyone who can update core or install plugins
/// or themes.
pub fn grant_install_languages(mut allcaps: PhpValue) -> PhpValue {
    if ["update_core", "install_plugins", "install_themes"]
        .iter()
        .any(|cap| granted(&allcaps, cap))
    {
        set(
            &mut allcaps,
            skey(b"install_languages"),
            PhpValue::Bool(true),
        );
    }
    allcaps
}

/// `wp_maybe_grant_resume_extensions_caps()`: `resume_plugins` with `activate_plugins`, `resume_themes` with
/// `switch_themes`.
pub fn grant_resume_extensions(mut allcaps: PhpValue) -> PhpValue {
    if granted(&allcaps, "activate_plugins") {
        set(&mut allcaps, skey(b"resume_plugins"), PhpValue::Bool(true));
    }
    if granted(&allcaps, "switch_themes") {
        set(&mut allcaps, skey(b"resume_themes"), PhpValue::Bool(true));
    }
    allcaps
}

/// `wp_maybe_grant_site_health_caps()`: `view_site_health_checks` with `install_plugins`, when
/// `super_admin_or_single` (`! is_multisite() || is_super_admin( $user->ID )`), which the caller decides only when
/// `install_plugins` is granted, as WordPress's `&&` does.
pub fn grant_site_health(mut allcaps: PhpValue, super_admin_or_single: bool) -> PhpValue {
    if granted(&allcaps, "install_plugins") && super_admin_or_single {
        set(
            &mut allcaps,
            skey(b"view_site_health_checks"),
            PhpValue::Bool(true),
        );
    }
    allcaps
}

/// Whether `wp_maybe_grant_site_health_caps()` needs its multisite check at all: only when `install_plugins` is
/// granted.
pub fn site_health_needs_check(allcaps: &PhpValue) -> bool {
    granted(allcaps, "install_plugins")
}
