# speedyspec-admin-media

The admin's media routes under `ss-admin-api/v1`, in plain Rust over ports: what the detached admin's Media Library
writes (`wp-includes/admin/media-actions.php` and `upload-page.php` in the reference).

- `POST media/bulk` (`ss-admin-api/media-bulk`): the Media Library's bulk actions.
- `POST media/attach` (`ss-admin-api/media-attach`): Attach and Detach.
- `POST media/upload` (`ss-admin-api/media-upload`): the async upload, answering the uploaded item and the
  `X-WP-Upload-Attachment-ID` header. `$_POST` and `$_FILES` stay the request's.

A route whose WordPress area is not bound (`media`, `uploads`, `posts`) answers 501 `ss_admin_unavailable` after its
permission check, before anything changes.
