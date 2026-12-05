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
- `POST privacy/requests/{id}/export` (`ss-admin-api/privacy-export`, an operation) and
  `POST privacy/requests/{id}/erase` (`ss-admin-api/privacy-erase`, an operation): one page of an exporter or
  eraser, as the Ajax handlers run it (`wp_admin_privacy_export_page()`, `wp_admin_privacy_erase_page()`): the
  request, the registration filter (`wp_privacy_personal_data_exporters` / `_erasers`), the index and page checks,
  the plugin's callback and the checks of its answer, each refused with classic's text (400 `privacy_step_failed`);
  then the page filter (`wp_privacy_personal_data_export_page` / `_erasure_page`), where core's step writes the
  export file or completes the erasure. The step runs inside the write scope and the `PrivacyStep` bracket
  (`wp_doing_ajax` true, `wp_die()` caught, output buffered, all put back): a `wp_send_json_error()` is 400 with its
  text, a `wp_send_json_success()` 200 with its data, any other `wp_die()` 500 `privacy_step_died`, an exception
  `privacy_write_failed`. An export answer keeps `url` only for an http(s) scheme; an erase answer is normalised to
  `{ items_removed, items_retained, messages, done }`. The capability check uses the Ajax handlers' text; without
  the requests or core's step filters (`PersonalDataPages`) the step is not run: 501 `privacy`.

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

The WordPress helpers (`is_email()`, `_n()`, `esc_html()`) and the steps' plugin PHP (the registration filters,
whose callables Rust cannot hold, the registered callback, the page filters, whose answer may be a `WP_Error`) are
the `PrivacyHelpers` port `speedyspec-admin-php` implements over PHP.

Depends on contracts, `speedyspec-admin` (the text algorithms) and `speedyspec-admin-shell` (its helper and hook
ports, its argument checks and write bracket) only.
