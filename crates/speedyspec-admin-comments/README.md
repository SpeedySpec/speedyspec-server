# speedyspec-admin-comments

The admin's comment routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's comment
screens write and read (`WP_REST_Admin_Comments_Controller` and `wp-includes/admin/comment-moderation.php`,
`comments-page.php`, `comment.php`, `comment-edit-page.php` and `comment-moderate-page.php` in the reference).

- `GET comments` (`ss-admin-api/comments-list`): the Comments list.
- `POST comments/bulk` (`ss-admin-api/comments-bulk`): the list's bulk actions, Undo, and Empty Spam or Trash.
- `comments/{id}` (`ss-admin-api/comments-item`): `DELETE` deletes (to the Trash when it is on); `POST`, `PUT` and
  `PATCH` save Quick Edit's or the Edit Comment page's fields.
- `POST comments/{id}/status` (`ss-admin-api/comments-status`): approve, unapprove, spam, unspam, trash, untrash.
- `POST comments/{id}/reply` (`ss-admin-api/comments-reply`): a reply, approving a pending comment first.

Every route checks its arguments first, as the REST server does (400 `rest_missing_callback_param` and
`rest_invalid_param`, `screen` through `validate_screen`), then the controller's permission checks in its order:
401, then 404 `rest_comment_invalid_id`, then 403 `rest_cannot_edit` or `rest_forbidden`. With the comments area
unbound, the capability is checked on the request's id and 501 `ss_admin_unavailable` (area `comments`) follows.
A route whose task has not landed answers 501 area `comments` after those checks.

The comments are read and written through the `Comments`, `CommentWrites` and `CommentTemplates` contracts of
`speedyspec-wp-comments-contracts`, the posts through `Posts`, and capabilities, `edit_comment` included, through
`Identity::can`. The Dashboard's comment row, views and glance are `speedyspec-admin-content`'s `comments` module,
shared with the Dashboard area.
