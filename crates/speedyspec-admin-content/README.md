# speedyspec-admin-content

The pieces the admin's content routes share under `ss-admin-api/v1`: the posts, media, terms, comments, links and
dashboard area crates build on them. Plain Rust over ports; no PHP.

- `ContentPorts`: what a content route reads through, built per request by `speedyspec-admin-php`. An area that is not
  converted yet is `None`, and a route that needs it answers 501 (`errors::require`). `ContentHelpers` are the
  WordPress helpers still called in PHP; each area task adds the ones it uses. `TextRedirects` lets them answer
  `speedyspec_admin::redirect_target()`.
- `form_values()`: a request's JSON fields as the classic form posts them (`true` is `"1"`, `false` `""`, `null` left
  out; arrays only where the form has them, else 400 `rest_invalid_param`), unslashed or slashed for PHP.
- `ScalarQuery`: a list's query, scalars only, in the request's order (`_wp_admin_comments_scalar_query()`);
  `absint_ids()`: a bulk action's ids as the posts and media controllers read them (zeros dropped).
- `posts_sendback()` and `media_location()`: the list URL a bulk action starts from (`_wp_admin_posts_bulk_sendback()`,
  `_wp_admin_media_bulk_location()`).
- `parse_args()`: a route's arguments read and checked as WordPress's REST server does before the permission
  callback: required (`rest_missing_callback_param`), the route's own validate callbacks, then each type, `enum` and
  `minimum` (`rest_invalid_param`, every refusal at once, with `data.params` and `data.details`).
- `validate_screen()`: a `screen` argument must have an answer builder, after the family's
  `wp_admin_{post,term,comment}_answer_builders` filter.
- `errors`: the content routes' REST errors (401, 403, 501, the 400 envelopes) and `run_write()` /
  `run_without_posted_body()`: a helper failure before a write stops the route; one inside belongs to the write scope.
- `operation()` and `route_name()`: an area's operations on the shell's model. Each area crate exports
  `<area>_registrar( ports ) -> Registrar` and `<area>_operations( ports ) -> Vec<ContentOperation>`.

Follow-up: `operation()` copies the shell's private `operation()` with the route's path parameters declared on the
input; move one shared builder into `speedyspec-admin` and use it from both.
