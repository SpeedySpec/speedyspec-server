# speedyspec-admin-dashboard

The admin's Dashboard routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's Dashboard
reads and writes (`WP_REST_Admin_Dashboard_Controller` and `wp-includes/admin/dashboard-page.php` in the reference).

- `GET dashboard` (`ss-admin-api/dashboard`, an operation): the Dashboard's data, for `context` `site`, `network` or
  `user` and the Dashboard's `path`.
- `POST dashboard/quick-draft` (`ss-admin-api/dashboard-quick-draft`, an operation): saves a Quick Draft.
- `dashboard/events` (`ss-admin-api/dashboard-events`, a plain route): `GET` gives the WordPress Events on load,
  `POST` searches a city's (`location`, required).
- `GET dashboard/news` (`ss-admin-api/dashboard-news`, an operation): the WordPress News feeds.

Every route first sets the admin context flags (`WP_ADMIN`, then `WP_NETWORK_ADMIN`, `WP_USER_ADMIN` or
`WP_BLOG_ADMIN`, as `wp_admin_maybe_define_admin_context()` does on every admin API request), then checks its
arguments as the REST server does (400 `rest_missing_callback_param` and `rest_invalid_param`), then the controller's
`check_dashboard()`: 401 `rest_not_logged_in`; 404 `rest_admin_page_not_found` when the context's admin does not exist
(the network and user admins only on a multisite) or its `index.php` page is not registered; 403 `rest_forbidden`
without the page's capability (`read`, `manage_network`, `exist`, or what its `capability_callback` answers). Quick
Draft checks the site Dashboard, then the `post` type's `create_posts` (403 `rest_cannot_create`).

`GET dashboard` loads the classic menu, enters the classic Dashboard screen (`dashboard`, `dashboard-network` or
`dashboard-user`) and runs the Dashboard's setup there; the plugin widgets are captured in it, and each part of the
answer is built in it on its own. A plugin widget or a part that fails is answered as a failed widget or with the
part's default, never as an error; the screen is left, then the meta boxes are restored.

The parts include the Welcome panel, the admin email reminder, the Screen Options and what the help depends on. As on
the classic screen, a `welcome` argument in `path` is saved to the user's `show_welcome_panel` on the site Dashboard
when it shows its Screen Options, so this `GET` can write.

The WordPress areas under the routes are reached through contracts: `speedyspec-wp-dashboard-contracts`
(`DashboardSetup`, `CommunityEvents`, `Feeds`, `HappyChecks`), the posts, comments and users contracts. An unbound
area answers its shape with `unavailable`, or 501 `ss_admin_unavailable` for a write.
