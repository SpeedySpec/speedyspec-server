# speedyspec-admin-terms

The admin's term routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's term screens
write and read (`WP_REST_Admin_Terms_Controller`, `WP_REST_Admin_Terms_Search_Controller` and
`wp-includes/admin/term-actions.php`, `terms-page.php` and `term-page.php` in the reference).

- `POST terms` (`ss-admin-api/terms-create`): the add form.
- `POST terms/bulk` (`ss-admin-api/terms-bulk`): the list's bulk actions (Delete, and the plugins' own).
- `POST terms/{id}` (`ss-admin-api/terms-update`): the term edit screen's save, answering its redirect.
- `DELETE terms/{id}` (`ss-admin-api/terms-delete`): the list's and the term edit screen's delete.
- `POST terms/{id}/inline` (`ss-admin-api/terms-inline`): Quick Edit.
- `GET terms/search` (`ss-admin-api/terms-search`): the tag boxes' search.

Every route checks its arguments first, as the REST server does (`args`: 400 `rest_missing_callback_param` and
`rest_invalid_param`, `screen` through `validate_screen`), then the controller's permission checks in its order
(`permissions`: 401, then 400 `invalid_taxonomy`, then 403 `term_forbidden`). A route whose task has not landed
answers 501 `ss_admin_unavailable` (area `terms`) after those checks, calling no term port.

The taxonomy registry is read through the `Taxonomies` port (unbound, area `terms`), the terms through the
`Terms` and `TermWrites` contracts of `speedyspec-wp-taxonomy-contracts`, and capabilities, meta capabilities
included, through `Identity::can`.
