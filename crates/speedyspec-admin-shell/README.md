# speedyspec-admin-shell

The admin shell's routes under `ss-admin-api/v1`, in plain Rust over ports.

- `GET session`: the signed-in user, a `wp_rest` nonce and the components they can open.
- `POST session` (`ss-admin-api/session-create`): signs in with a password, or with an application password
  WordPress's `Authorization: Basic` check authenticated, and answers a JWT session token. Same-site sign-ins also get
  WordPress's cookies and the token in an `HttpOnly` carrier cookie the gate reads.
- `DELETE session`: ends the sessions the request carries.
- `POST session/admin-email` (`ss-admin-api/session-admin-email`): answers the administration email verification.

Every WordPress area is reached through its contract (`speedyspec-wp-users-contracts`, the screen, scripts and sites
contracts); an unbound area answers as unavailable (`unavailable`, or 501 `ss_admin_unavailable`). The WordPress
helpers with no Rust port yet, the hooks and the cookies are ports `speedyspec-admin-php` implements over PHP.

Depends on contracts and `speedyspec-admin` (the redirect algorithms) only.
