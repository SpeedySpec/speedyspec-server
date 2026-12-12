#![doc = include_str!("../README.md")]
//!
//! ## In detail
//!
//! - [`comments_registrar`] registers the five comment routes, each an operation; [`comments_operations`] gives their
//!   contracts and handlers for the runtime to bind.
//! - [`list`] is `comments` GET: `get_items()` and `wp_admin_get_comments_list()`, with the list-page pieces the
//!   `edit-comments` builder shares (`_wp_admin_comments_transient_args()`, `_wp_admin_comments_list_path()`,
//!   `_wp_admin_comments_list_title()`).
//! - [`args`] holds the routes' arguments, as the controller registers them ([`args::specs`], [`args::parse`]), and
//!   the request's own reads (`$request['id']`, `$request['screen']`).
//! - [`permissions`] holds the controller's checks (`get_comment`, `check_moderation`, `check_edit`, `check_list`,
//!   `check_screen_post`) and `wp_admin_can_moderate_comment()`.
//! - [`answer`] is the answer dispatch, `wp_admin_comment_answer()`, over the four core builders and the plugins'.
//! - [`builders`] holds the four core builders: `dashboard` (`wp_admin_comment_moderation_answer()`),
//!   `edit-comments` (`wp_admin_comments_list_answer()`), `comment` (`_wp_admin_comment_edit_answer()`) and
//!   `comment-moderate` (`_wp_admin_comment_moderate_answer()`).
//! - [`bulk`] is `comments/bulk`: `bulk_items()`, `wp_admin_bulk_comments()` and the list URLs it starts from.
//! - [`redirect`] is where the classic `*comment` handlers redirect, `wp_admin_comment_action_redirect()`.
//! - `comments/{id}` dispatches on the method (`item`): [`delete`] is its `DELETE`, `delete_item()` and
//!   `wp_admin_delete_comment()`; [`edit`] its `POST`, `PUT` and `PATCH`, `update_item()`, `wp_admin_edit_comment()`
//!   and `wp_admin_prepare_comment_edit()`.
//! - [`status`] is `comments/{id}/status`: `update_status()`, `wp_admin_moderate_comment()` and
//!   `wp_admin_run_comment_handler()`.
//! - [`reply`] is `comments/{id}/reply`: `create_reply()`, `wp_admin_can_reply_to_comment()` and
//!   `wp_admin_reply_to_comment()`.
//!
//! The Dashboard's comment row, views and glance, which 7D's widgets share, live in
//! `speedyspec_admin_content::comments` (Ruling C9).
//!
//! Patterns: Ports and Adapters (every dependency is a port in `ContentPorts`); Service Locator, optional (the ports
//! are resolved per request by the factory the registrar is given); Interpreter (each route's argument list, read
//! by `speedyspec_admin_content::parse_args`); Strategy (the answer builder per screen, behind `AnswerBuilders`).

pub mod answer;
pub mod args;
pub mod builders;
pub mod bulk;
pub mod delete;
pub mod edit;
mod item;
pub mod list;
mod operations;
pub mod permissions;
pub mod redirect;
pub mod refused;
pub mod reply;
pub mod status;

pub use operations::{comments_operations, comments_registrar};

/// `GET comments`: the Comments list.
pub const COMMENTS_LIST: &str = "ss-admin-api/comments-list";
/// `POST comments/bulk`: the list's bulk actions, Undo, and Empty Spam or Trash.
pub const COMMENTS_BULK: &str = "ss-admin-api/comments-bulk";
/// `comments/{id}`: `DELETE` deletes, `POST`, `PUT` and `PATCH` edit; the handler dispatches on the call's method.
pub const COMMENTS_ITEM: &str = "ss-admin-api/comments-item";
/// `POST comments/{id}/status`: moderation.
pub const COMMENTS_STATUS: &str = "ss-admin-api/comments-status";
/// `POST comments/{id}/reply`: a reply.
pub const COMMENTS_REPLY: &str = "ss-admin-api/comments-reply";
