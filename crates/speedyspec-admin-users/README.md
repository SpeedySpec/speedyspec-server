# speedyspec-admin-users

The admin's People routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's Users, Add
User, Profile, Edit User and Authorize Application screens write (`WP_REST_Admin_Users_Controller` and
`wp-includes/admin/user-actions.php` in the reference).

- `GET users/generate-password`: a new password, as `wp_ajax_generate_password()`.
- `POST users/me/color-scheme`: the signed-in user's admin color scheme, as `wp_ajax_save_user_color_scheme()`.
- `DELETE users/me/email-change` (`ss-admin-api/users-email-change-dismiss`): cancels a pending email change, as
  `user-edit.php`'s `dismiss`.
- `POST users` (`ss-admin-api/users-create`): the Add User form, as `user-new.php`'s `createuser`
  (`wp_admin_create_user()`): on a single site the user is added, on a network signed up (and activated at once with
  `noconfirmation`); answered as where the form redirects.
- `POST users/{id}` (`ss-admin-api/users-update`): the Profile and Edit User form (`wp_admin_save_user()`). One's own
  new email is never written: it is stored as `_new_email` and a confirmation is mailed
  (`wp_admin_request_email_change()`). A form's errors answer all at once, as `data.errors`.
- `POST users/existing` (`ss-admin-api/users-add-existing`) and `GET users/suggest` (`ss-admin-api/users-suggest`):
  the multisite Add Existing User form (`wp_admin_add_existing_user()`) and the users its field suggests.
- `POST users/bulk` (`ss-admin-api/users-bulk`): a bulk action of the Users list, each a Strategy: `promote`
  (`wp_admin_change_roles()`), `resetpassword` (`wp_admin_send_password_resets()`), `delete` and `remove` (their
  confirmation), or a plugin's (`handle_bulk_actions-users` in the `users` screen, through the `BulkActions` port,
  which captures a handler's redirect). Every ID is checked first: one refused ID refuses the batch, nothing written.
- `POST users/delete` and `POST users/remove`: the confirmed Delete Users form on a single site
  (`wp_admin_delete_users()`: the caller is never deleted, every ID checked first) and the Remove Users form on a
  network (`wp_admin_remove_users()`: a user the caller may not remove is skipped). `ids` are read as
  `absint` plus `array_filter`.

The permission checks are the reference controller's, in its order: signed in (401), the capability (403
`user_forbidden`), and for a user's own screens `_wp_admin_user_edit_refusal()` (404 `invalid_user`, the multisite
`enable_edit_any_user_configuration` rule, 403 `edit_user`). An unbound area answers 501 after them.

Every write runs inside the `WriteScope` port (`$_POST` empty, a `wp_die()` or exception answered as
`user_write_died` or `user_write_failed`). The WordPress helpers, hooks, color schemes, the `IS_PROFILE_PAGE`
constant and the user forms' by-reference hooks and filter swaps (`FormHooks`) are ports `speedyspec-admin-php`
implements over PHP.

Depends on contracts, `speedyspec-admin` (the redirect and text algorithms) and `speedyspec-admin-shell` (its helper
and hook ports, and its operation type) only.
