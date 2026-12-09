//! The media bulk route signed in as the administrator: stock WordPress's `wp-admin/v1` against SpeedySpec's
//! `ss-admin-api/v1`, over the same MySQL data. Reported, never a gate. See the shared harness for what each side runs
//! and the environment (`SPEEDYSPEC_BENCH_*`).
//!
//! The case: `POST media/bulk` `trash` of attachment 30 (put back before each sample). With `screen` and `media`
//! unbound in the worker the route answers 501, so the `speedyspec` side is reported unavailable.

#[path = "../../speedyspec-admin-parity/benches/content/mod.rs"]
mod content;

use content::Case;

const RESTORE_30: &str = "DELETE FROM wp_postmeta WHERE post_id = 30 AND meta_key IN ('_wp_trash_meta_status', '_wp_trash_meta_time'); \
UPDATE wp_posts SET post_status = 'inherit', post_name = 'media-trash' WHERE ID = 30;";

const CASES: [Case; 1] = [Case {
    name: "media-bulk-trash",
    method: "POST",
    route: "/media/bulk",
    query: "",
    body: r#"{"action":"trash","ids":[30]}"#,
    before: RESTORE_30,
    signed_out: false,
    status: 200,
}];

fn main() {
    content::main("media routes", &CASES);
}
