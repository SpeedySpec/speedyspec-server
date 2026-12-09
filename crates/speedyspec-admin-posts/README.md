# speedyspec-admin-posts

The admin's posts routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's Posts list
writes and reads (`wp-includes/admin/post-actions.php` and `posts-page.php` in the reference).

- `POST posts/{id}/inline` (`ss-admin-api/posts-inline`): Quick Edit. Saves the form's fields (those left out keep
  the post as it is) through `PostEditing::edit_post`, refused with 409 while another user holds the lock, and answers
  the post's list row for the request's `screen` (`null`, with `list-tables` unavailable, when the list tables are
  not bound). Needs `post-editing`, `terms` and `users` (501 otherwise).
- `POST posts/bulk` (`ss-admin-api/posts-bulk`): the Posts list's bulk actions (Trash, Restore and Undo, Delete,
  Empty Trash, Bulk Edit, and the plugins' own) in the list's classic screen, answering where to go. Each action
  needs its areas (`posts`; `post-editing` for the locks, Undo, Empty Trash and Bulk Edit; `media` to delete an
  attachment), 501 before anything changes otherwise.
- `POST posts/{id}/{trash|untrash|delete}` (`ss-admin-api/posts-action`): the row actions.
- `GET posts/locks` (`ss-admin-api/posts-locks`): the lock indicator.
- `GET posts/find` (`ss-admin-api/posts-find`): Find Posts.

Every other route answers 501 `ss_admin_unavailable` (area `posts`) until its task lands. The permission checks
([`permissions`]) are the controllers': argument validation first (`speedyspec_admin_content::parse_args`), then 401,
then the route's own order, then the 501 checks.
