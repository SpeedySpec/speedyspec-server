//! The posts routes signed in as the administrator: stock WordPress's `wp-admin/v1` against SpeedySpec's
//! `ss-admin-api/v1`, over the same MySQL data. Reported, never a gate. See the shared harness for what each side runs
//! and the environment (`SPEEDYSPEC_BENCH_*`).
//!
//! The cases: `GET posts/find` (empty `ps`), `GET posts/locks` (10 ids), `POST posts/bulk` with no action, and
//! `POST posts/{id}/untrash` of fixture post 17 (put back in the Trash before each sample). A case the worker answers
//! with a 501 or only `unavailable` is reported unavailable.

#[path = "../../speedyspec-admin-parity/benches/content/mod.rs"]
mod content;

use content::Case;

const RETRASH_17: &str = "DELETE FROM wp_postmeta WHERE post_id = 17 AND meta_key IN ('_wp_trash_meta_status', '_wp_trash_meta_time'); \
INSERT INTO wp_postmeta (post_id, meta_key, meta_value) VALUES (17, '_wp_trash_meta_status', 'publish'), (17, '_wp_trash_meta_time', UNIX_TIMESTAMP()); \
UPDATE wp_posts SET post_status = 'trash', post_name = 'row-untrash__trashed' WHERE ID = 17;";

const CASES: [Case; 4] = [
    Case {
        name: "posts-find",
        method: "GET",
        route: "/posts/find",
        query: "ps=",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "posts-locks",
        method: "GET",
        route: "/posts/locks",
        query: "ids%5B%5D=5&ids%5B%5D=6&ids%5B%5D=7&ids%5B%5D=8&ids%5B%5D=9&ids%5B%5D=15&ids%5B%5D=16&ids%5B%5D=18&ids%5B%5D=20&ids%5B%5D=21&postType=post",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "posts-bulk-no-action",
        method: "POST",
        route: "/posts/bulk",
        query: "",
        body: r#"{"action":"-1","ids":[5],"postType":"post"}"#,
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "posts-untrash",
        method: "POST",
        route: "/posts/17/untrash",
        query: "",
        body: "{}",
        before: RETRASH_17,
        signed_out: false,
        status: 200,
    },
];

fn main() {
    content::main("posts routes", &CASES);
}
