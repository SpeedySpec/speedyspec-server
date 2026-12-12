# speedyspec-admin-shell

The admin shell's routes under `ss-admin-api/v1`, in plain Rust over ports.

- `GET router` (`ss-admin-api/router`): the manifest the detached admin starts from (version, locale, user, menu,
  import map, component replacements, slots, `features`) and, for a `path`, the page: a registered page (with its
  data, help and current menu item, or refused with the classic screen's message), an importer screen, or a classic
  screen (`core/legacy`; a plugin page also names its `screens/<page>` route).
- `GET session`: the signed-in user, a `wp_rest` nonce and the components they can open.
- `POST session` (`ss-admin-api/session-create`): signs in with a password, or with an application password
  WordPress's `Authorization: Basic` check authenticated, and answers a JWT session token. Same-site sign-ins also get
  the token in an `HttpOnly` carrier cookie the gate reads. The JWT is the session: no sign-in is ever sent WordPress's
  login cookies.
- `DELETE session`: ends the sessions the request carries.
- `POST session/admin-email` (`ss-admin-api/session-admin-email`): answers the administration email verification.
- `GET notices` (`ss-admin-api/notices`): what a native page's classic admin notice callbacks print, each on its
  own, and the scripts and styles they queue after the classic admin's baseline scripts.
- `GET screen-assets` (`ss-admin-api/screen-assets`): the scripts and styles a native page's classic screen queues on
  `admin_enqueue_scripts`, its screen globals, and whether a plugin's script is among them.
- `GET screens/{page}` (`ss-admin-api/screens-render`): a classic plugin page (`add_menu_page()`,
  `add_submenu_page()`, not registered with `register_admin_page()`) run as `wp-admin/admin.php?page={page}` runs it,
  each part kept on its own: `{title, body, head, footer, notices, scripts, styles, screen}`. A redirect answers its
  `wp_admin_redirect_target()`, a `wp_die()` its error, an `exit` the parts printed before it. `{page}` is one path
  segment (`/` as `%2F`); the other query arguments are the page's `$_GET`.
- `POST screens/{page}` (`ss-admin-api/screens-post`): a form the plugin page printed, form-encoded, with its
  `action` in `action_url`: to the page itself (re-rendered with the form as its `$_POST`), to `options.php` (the
  Settings API's save, `_wp_update_options_page()`; the core settings groups save through their own routes) or to
  `admin-post.php` (`admin_post_{action}`; its redirect, else 204). Any other action is 400
  `ss_admin_invalid_action`; while the nonces area is unbound, every post is 501 before anything runs.
- `GET translations`: a text domain's Jed locale data from the language files WordPress loads (core's `default`, a
  plugin's or a theme's through the i18n contracts' `TextDomainDirectories`), with the requested page's script
  translations merged in, an `ETag` and `If-None-Match` 304s. `wp-admin-site` needs no sign-in.
- `GET sites`: the signed-in user's sites (the current site on a single site; on a network, the user's sites and a
  super admin's `include`). An unavailable area is named in the `X-SS-Admin-Unavailable` header.

At the app's root, not under the REST root, `gate` answers the server's gate and the public probes:
`/ss-admin-api/v1/gate/site` (installed, maintenance), `/ss-admin-api/v1/gate/session` (the carrier cookie's JWT and
the user's pages; 401 otherwise), `/ss-admin-api/v1/gate/changes` (the server's own calls only), `/healthz`,
`/readyz` and `/versionz` (the runtime's version through the `speedyspec_versionz` filter). The admin API app's
release manifest that names them is `release/admin-api/speedyspec-release.json`.

Every WordPress area is reached through its contract (`speedyspec-wp-users-contracts`, the screen, scripts, sites
and i18n contracts); an unbound area answers as unavailable (`unavailable`, or 501 `ss_admin_unavailable`). The WordPress
helpers with no Rust port yet, the hooks and the cookies are ports `speedyspec-admin-php` implements over PHP.

Depends on contracts and `speedyspec-admin` (the redirect algorithms and the menu builder) only.
