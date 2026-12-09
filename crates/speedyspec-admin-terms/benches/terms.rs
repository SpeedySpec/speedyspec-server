//! The term routes: stock WordPress's `wp-admin/v1` against SpeedySpec's `ss-admin-api/v1`, over the same MySQL data.
//! Reported, never a gate. See the shared harness for what each side runs and the environment (`SPEEDYSPEC_BENCH_*`).
//!
//! The cases:
//! - `POST terms`, signed out (the 401 path);
//! - `POST terms/bulk` with no ids (the redirect path, which needs no `terms` port);
//! - `GET terms/search` with `q=ca` over post tags, as the administrator;
//! - `POST terms` as the administrator: stock creates a category (removed again before each sample), the worker has no
//!   `terms` port bound and answers 501, so that side is reported unavailable.

#[path = "../../speedyspec-admin-parity/benches/content/mod.rs"]
mod content;

use content::Case;

const REMOVE_CREATED: &str = "DELETE tt, t FROM wp_term_taxonomy tt JOIN wp_terms t ON t.term_id = tt.term_id WHERE t.name = 'Bench Term';";

const CASES: [Case; 4] = [
    Case {
        name: "terms-create-signed-out",
        method: "POST",
        route: "/terms",
        query: "",
        body: r#"{"name":"Signed Out","taxonomy":"category"}"#,
        before: "",
        signed_out: true,
        status: 401,
    },
    Case {
        name: "terms-bulk-no-ids",
        method: "POST",
        route: "/terms/bulk",
        query: "",
        body: r#"{"action":"delete","ids":[],"list":{"taxonomy":"category"},"taxonomy":"category"}"#,
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "terms-search",
        method: "GET",
        route: "/terms/search",
        query: "taxonomy=post_tag&q=ca",
        body: "",
        before: "",
        signed_out: false,
        status: 200,
    },
    Case {
        name: "terms-create",
        method: "POST",
        route: "/terms",
        query: "",
        body: r#"{"taxonomy":"category","name":"Bench Term","parent":-1,"description":"","slug":"","list":{"taxonomy":"category"}}"#,
        before: REMOVE_CREATED,
        signed_out: false,
        status: 200,
    },
];

fn main() {
    content::main("terms routes", &CASES);
}
