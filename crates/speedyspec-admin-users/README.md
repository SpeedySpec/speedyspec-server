# speedyspec-admin-users

The admin's People routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's Users, Add
User, Profile, Edit User and Authorize Application screens write (`WP_REST_Admin_Users_Controller` and
`wp-includes/admin/user-actions.php` in the reference).

- `GET users/generate-password`: a new password, as `wp_ajax_generate_password()`.
- `POST users/me/color-scheme`: the signed-in user's admin color scheme, as `wp_ajax_save_user_color_scheme()`.
- `DELETE users/me/email-change` (`ss-admin-api/users-email-change-dismiss`): cancels a pending email change, as
  `user-edit.php`'s `dismiss`.
- `POST users`, `POST users/{id}`, `POST users/existing`, `GET users/suggest`, `POST users/bulk`, `POST users/delete`,
  `POST users/remove`, `DELETE users/{id}/sessions`, `POST users/{id}/password-reset`,
  `GET users/{id}/application-passwords` and `POST application-passwords/authorize` are registered and answer 501
  `ss_admin_unavailable` (`users`) until they are ported.

The permission checks are the reference controller's, in its order: signed in (401), the capability (403
`user_forbidden`), and for a user's own screens `_wp_admin_user_edit_refusal()` (404 `invalid_user`, the multisite
`enable_edit_any_user_configuration` rule, 403 `edit_user`). An unbound area answers 501 after them.

Every write runs inside the `WriteScope` port (`$_POST` empty, a `wp_die()` or exception answered as
`user_write_died` or `user_write_failed`). The WordPress helpers, hooks, color schemes and the `IS_PROFILE_PAGE`
constant are ports `speedyspec-admin-php` implements over PHP.

Depends on contracts, `speedyspec-admin` (the redirect and text algorithms) and `speedyspec-admin-shell` (its helper
and hook ports, and its operation type) only.
