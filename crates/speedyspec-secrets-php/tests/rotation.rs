//! Master-key rotation from PHP: `rotate_master_key()` re-wraps every secret of every scope under the new key,
//! `retire_previous_secrets()` drops the PREVIOUS slots, and once the old key is gone every secret still reads. PHP
//! boots once per process (`harness = false`); each check runs in a fresh request, as user 1 (a super admin).

mod support;

use support::{KEY_A, keyring};

const KEY_B: [u8; 32] = [0xb2; 32];
const KEY_C: [u8; 32] = [0xc3; 32];

fn main() {
    let site = support::boot();
    let rebind = |current: &[u8; 32], previous: Option<&[u8; 32]>| {
        site.area
            .bind_defaults(site.storage.clone(), keyring(current, previous));
    };
    let mut ok = true;

    // Under A: two versions of a site secret on blog 1, one on blog 2, and a network secret (a multisite of two).
    ok &= site.check(
        "seed_under_a",
        r#"$GLOBALS['t_multisite'] = true;
        $ok = true === set_secret('rot.site', 'first-plain') && true === set_secret('rot.site', 'second-plain')
            && true === set_network_secret('rot.net', 'network-plain');
        switch_to_blog(2);
        $ok = $ok && true === set_secret('rot.blog2', 'blog2-plain');
        restore_current_blog();
        return $ok;"#,
    );
    // One secret under a key the rotation will not hold.
    rebind(&KEY_C, None);
    ok &= site.check(
        "seed_under_c",
        "$GLOBALS['t_multisite'] = true; return true === set_secret('rot.orphan', 'orphan-plain');",
    );

    rebind(&KEY_B, Some(&KEY_A));
    ok &= site.check(
        "denied_user_cannot_rotate",
        r#"$GLOBALS['t_multisite'] = true;
        $GLOBALS['t_user'] = 2;
        $r = rotate_master_key(); $t = retire_previous_secrets();
        return $r instanceof \WP_Error && 'secrets_denied' === $r->get_error_code()
            && $t instanceof \WP_Error && 'secrets_denied' === $t->get_error_code();"#,
    );
    ok &= site.check(
        "rotate_rewraps_every_scope_and_counts_failures",
        r#"$GLOBALS['t_multisite'] = true;
        $GLOBALS['t_sites'] = [1, 2];
        $first = rotate_master_key();
        $again = rotate_master_key();
        if (str_contains(var_export([$first, $again], true), 'plain')) { return 'leaked'; }
        return ['rotated' => 3, 'failed' => 1] === $first && ['rotated' => 0, 'failed' => 1] === $again
            ? true : [$first, $again];"#,
    );
    ok &= site.check(
        "retire_drops_previous",
        r#"$GLOBALS['t_multisite'] = true;
        $GLOBALS['t_sites'] = [1, 2];
        delete_secret('rot.orphan');
        $retired = retire_previous_secrets();
        return ['retired' => 1, 'failed' => 0] === $retired
            && null === get_secret('rot.site', SecretVersion::PREVIOUS) ? true : $retired;"#,
    );

    // A is gone from the environment: everything still reads under B alone.
    rebind(&KEY_B, None);
    ok &= site.check(
        "readable_after_old_key_is_removed",
        r#"$GLOBALS['t_multisite'] = true;
        $ok = 'second-plain' === get_secret('rot.site')->reveal() && 'network-plain' === get_network_secret('rot.net')->reveal();
        switch_to_blog(2);
        $ok = $ok && 'blog2-plain' === get_secret('rot.blog2')->reveal();
        restore_current_blog();
        return $ok;"#,
    );

    support::finish(ok);
}
