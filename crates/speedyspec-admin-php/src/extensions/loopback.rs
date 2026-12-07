//! [`PhpLoopbackCookies`]: the credential the file editor's loopback check carries (R7).
//!
//! The loopback carries the JWT that authenticated the save, as the carrier cookie (`ss_admin_session_{COOKIEHASH}`),
//! which the authenticator accepts on the pages the loopback loads. No WordPress session or auth cookie is minted:
//! the JWT is SpeedySpec's credential. An application-password JWT is passed as any other, being the caller's own. A
//! request with no JWT (a WordPress cookie session, or an application password over Basic) gets none, and the
//! editor reverts a change its check cannot confirm, as without a session.
//!
//! The adapter's obligation is unchanged: the cookie is sent only on a live scrape, only to the site's own host,
//! host-only. Its value is a [`Secret`](speedyspec_wp_filesystem_contracts::Secret): it is in no answer, log or
//! `Debug` output.

use speedyspec_admin_extensions::LoopbackCookies;
use speedyspec_admin_shell::carrier_cookie_name_for;
use speedyspec_wp_filesystem_contracts::LoopbackAuth;

use crate::auth::verified_token;
use crate::exit_answer::exiting;
use crate::wp::constant;

/// The loopback credential: the request's verified JWT under the carrier cookie's name.
pub struct PhpLoopbackCookies;

impl LoopbackCookies for PhpLoopbackCookies {
    fn mint(&self) -> Option<LoopbackAuth> {
        if exiting() {
            return None;
        }
        let cookie_value = verified_token()?;
        Some(LoopbackAuth {
            cookie_name: carrier_cookie_name_for(&constant("COOKIEHASH")?),
            cookie_value,
        })
    }
}
