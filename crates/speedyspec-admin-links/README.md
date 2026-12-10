# speedyspec-admin-links

The admin's link routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's Link Manager
screens write (`WP_REST_Admin_Links_Controller` and `wp-includes/admin/link-actions.php` in the reference).

- `POST links` (`ss-admin-api/links-create`): the Add Link form, answering where it redirects (the referer, with
  `added=true` when the link was added).
- `links/{id}` (`ss-admin-api/links-item`): `POST` saves the Edit Link form, `DELETE` deletes the link; both answer
  the Links list.
- `POST links/categories` (`ss-admin-api/links-categories`): the Categories box's Add New Category.

These are plain routes: none builds its answer through a filter. `POST links/bulk` (`ss-admin-api/links-bulk`), the
list's bulk actions, is an operation of its own: it fires `current_screen` (the `link-manager` screen entered) and,
for an action other than `delete`, the plugins' `handle_bulk_actions-link-manager`, isolated, a handler's redirect
captured. `delete` answers the list with `deleted=` the count of ids given; no action or no ids answer the list
without running anything.

Every route checks its arguments first, as the REST server does (400 `rest_missing_callback_param` and
`rest_invalid_param`), then the controller's `permissions_check()`: 401 `rest_not_logged_in`, then `manage_links`
through `Identity::can` (403 `link_forbidden`). Nobody has `manage_links` while the Link Manager is off:
`map_meta_cap()` maps it to `do_not_allow`. Then a route whose area is unbound answers 501 `ss_admin_unavailable`
(area `links`, or `terms` for Add New Category), calling no port.

Every write runs inside `WriteScope::run( "link", .. )`, the controller's `write()`: a `wp_die()` answers
`link_write_died`, a throw `link_write_failed` (500). The links are read and written through the `Bookmarks` and
`BookmarkWrites` contracts of `speedyspec-wp-links-contracts`, the link categories through `Taxonomies` and
`TermWrites` of `speedyspec-wp-taxonomy-contracts`.
