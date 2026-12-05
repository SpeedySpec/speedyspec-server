# speedyspec-admin-privacy

The admin's personal data request routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's
Export Personal Data and Erase Personal Data screens write (`WP_REST_Admin_Privacy_Requests_Controller` and
`wp-includes/admin/privacy-actions.php` in the reference).

- `POST privacy/requests` (`ss-admin-api/privacy-requests-create`): Add, as the screen's form
  (`wp_admin_privacy_add_request()`): the requester's username or email address, `sanitize_text_field()`'d; a
  username is looked up by login for its email address; a request the requester confirms is created pending and sent
  its confirmation.
- `POST privacy/requests/bulk` (`ss-admin-api/privacy-requests-bulk`): a bulk action of the request lists, each a
  Strategy (`wp_admin_privacy_bulk_requests()`): `resend` and `complete` through the privacy area, `delete` through
  `wp_delete_post( $id, true )` (posts only, so it works while the privacy area is unbound). Any other action is
  400 `privacy_bulk_unknown`.
- `POST privacy/requests/{id}/retry` (`ss-admin-api/privacy-requests-retry`): the Retry button of a failed request
  (`wp_admin_privacy_retry_request()`), of the body's type, else the request's own.

The permission check is the reference controller's, in its order: signed in (401), then the capability of the screen
of the request type (403 `privacy_requests_forbidden` with the screen's text): `export_others_personal_data` for
exports, both `erase_others_personal_data` and `delete_users` for erasures. No id is read before it. Then every id
is kept to `user_request` posts of the screen's type, all or nothing (400 `privacy_request_invalid`), before
anything changes. An unbound area answers 501 after them.

Every write runs inside the `WriteScope` port with the prefix `privacy` (`$_POST` empty, a `wp_die()` or exception
answered as `privacy_write_died` or `privacy_write_failed`, as is any port's failure inside it). The answer is
`{ notices: [{ type, code, markup }], list }`: the notices the classic screen shows after the write, their markup cut
to the inline subset, and the screen's list for the `query` given, through the `PrivacyRequestList` port. Until the
People pages exist that port is unbound: `list` is `null` (as the reference answers when the list cannot be read) and
the answer adds `unavailable: ["privacy-list"]`.

The WordPress helpers (`is_email()`, `_n()`) are the `PrivacyHelpers` port `speedyspec-admin-php` implements over PHP.

Depends on contracts, `speedyspec-admin` (the text algorithms) and `speedyspec-admin-shell` (its helper and hook
ports, its argument checks and write bracket) only.
