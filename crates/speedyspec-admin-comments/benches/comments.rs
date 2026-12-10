//! The comment routes: stock WordPress's `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, over the same MySQL
//! data. Reported, never a gate. See the shared harness for what each side runs and the environment
//! (`SPEEDYSPEC_BENCH_*`).
//!
//! The cases, as the administrator:
//! - `GET comments`: the worker has no `list-tables` (nor `comments`) bound and answers the frame (Ruling C7), so its
//!   row is reported "partial";
//! - `POST comments/bulk` with action `-1` (the no-op redirect, which needs no `comments` port);
//! - `POST comments/3/status` with `approve`: stock approves the seed's pending comment 3 (put back to pending, and
//!   post 45's count recounted, before each sample); the worker has no `comments` port bound and answers 501, so that
//!   side is reported unavailable.

#[path = "../../speedyspec-admin-parity/benches/content/mod.rs"]
mod content;

use content::Case;

const PENDING_AGAIN: &str = "UPDATE wp_comments SET comment_approved = '0' WHERE comment_ID = 3; \
UPDATE wp_posts SET comment_count = (SELECT COUNT(*) FROM wp_comments WHERE comment_post_ID = 45 \
AND comment_approved = '1') WHERE ID = 45;";

const CASES: [Case; 3] = [
    Case {
        name: "comments-list",
        method: "GET",
        route: "/comments",
        query: "",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "comments-bulk-no-action",
        method: "POST",
        route: "/comments/bulk",
        query: "",
        body: r#"{"action":"-1","ids":[3],"list":{"comment_status":"all","paged":"2"}}"#,
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "comments-status-approve",
        method: "POST",
        route: "/comments/3/status",
        query: "",
        body: r#"{"status":"approve"}"#,
        before: PENDING_AGAIN,
        signed_out: false,
        status: 200,
    },
];

fn main() {
    content::main("comments routes", &CASES);
}
