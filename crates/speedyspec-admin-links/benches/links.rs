//! The link routes: stock WordPress's `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, over the same MySQL data.
//! Reported, never a gate. See the shared harness for what each side runs and the environment (`SPEEDYSPEC_BENCH_*`).
//! The Link Manager must be on in the site (`link_manager_enabled` 1); the recording seed leaves it off.
//!
//! The cases, as the administrator:
//! - `POST links/bulk` with no ids (the redirect path, which needs no `links` port);
//! - `POST links/categories`: stock adds a link category (removed again before each sample), the worker has no
//!   `terms` port bound and answers 501, so that side is reported unavailable.

#[path = "../../speedyspec-admin-parity/benches/content/mod.rs"]
mod content;

use content::Case;

const REMOVE_CREATED: &str = "DELETE tt, t FROM wp_term_taxonomy tt JOIN wp_terms t ON t.term_id = tt.term_id \
WHERE tt.taxonomy = 'link_category' AND t.name = 'Bench Link Category';";

const CASES: [Case; 2] = [
    Case {
        name: "links-bulk-no-ids",
        method: "POST",
        route: "/links/bulk",
        query: "",
        body: r#"{"action":"delete","ids":[],"list":{"cat_id":"0","deleted":"2","orderby":"name"}}"#,
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "links-categories",
        method: "POST",
        route: "/links/categories",
        query: "",
        body: r#"{"names":"Bench Link Category"}"#,
        before: REMOVE_CREATED,
        signed_out: false,
        status: 200,
    },
];

fn main() {
    content::main("links routes", &CASES);
}
