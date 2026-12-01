//! As `parse.rs`, for `compat/query-parse-rest`: the same scenarios' REST shapes, with `REST_REQUEST` defined by the
//! area's setup (as the recording defined it), in a process of its own because a constant cannot be undefined.
//! Needs MySQL (`SPEEDYSPEC_TEST_MYSQL_URL`, database `<database>_query_parse`).

mod support;

fn main() {
    support::replay_and_native_calls(
        "query-parse-rest",
        "query_parse",
        support::OptionsText::Kept,
    );
}
