//! The core answer of a Quick Edit for the posts list (`wp_admin_posts_list_answer()`, the `edit-posts` builder of
//! `wp_admin_post_answer_builders()`): the saved post's row, as `wp_ajax_inline_save()` prints it after the save.
//!
//! The row is built by the list tables port, in the post type's `edit-{type}` screen with the list's query; the
//! pending comment count and every row filter run inside that implementation.
//!
//! Pattern: Transaction Script, over `Posts` and `ListTables`.

use speedyspec_admin_content::{ContentPorts, POSTS_TRANSIENT_ARGS, ScalarQuery};
use speedyspec_admin_contracts::with_unavailable;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_list_tables_contracts::{ListPart, ListRequest, ListTable};
use speedyspec_wp_posts_contracts::{Filter, PostId, PostRef};

use crate::post_types::cap;

/// `wp_admin_posts_list_answer( array( 'id' => $id, 'list' => $list ) )`: `{"id": id, "row": …}`, the row `null`
/// without the post, its type or the type's `edit_posts`, or when the table could not build it. With the list tables
/// unbound the row is `null` and `list-tables` is named unavailable. A `Posts` port error reads as no post (row `null`)
/// or no ancestors (level 0): an answer builder after a save that succeeded does not fail the request, and the
/// reference cannot fail there.
pub(crate) fn posts_list_answer(
    p: &ContentPorts,
    user: Option<u64>,
    id: i64,
    list: &Value,
) -> Value {
    let answer = |row: Value| Value::map([("id", Value::Int(id)), ("row", row)]);
    let Some(posts) = &p.posts else {
        return answer(Value::Null);
    };
    let Some(post_id) = u64::try_from(id).ok().filter(|id| *id > 0) else {
        return answer(Value::Null);
    };
    let Ok(Some(post)) = posts.get(PostRef::Id(PostId(post_id)), Filter::Raw) else {
        return answer(Value::Null);
    };
    let post_type = post.post_type.as_str();
    let Some(info) = p.helpers.post_type(post_type) else {
        return answer(Value::Null);
    };
    if !p.identity.can(user, &cap(&info, "edit_posts"), &[]) {
        return answer(Value::Null);
    }

    let mut query = ScalarQuery::from_list(list).without(POSTS_TRANSIENT_ARGS);
    // The list of the post's type.
    if post_type != "post" || query.get("post_type").is_some() {
        match query.0.iter_mut().find(|(key, _)| key == "post_type") {
            Some(entry) => entry.1 = post_type.to_owned(),
            None => query.0.push(("post_type".to_owned(), post_type.to_owned())),
        }
    }

    // Unbound, the row is not built: nothing more is read.
    let Some(tables) = &p.list_tables else {
        return with_unavailable(answer(Value::Null), &["list-tables"]);
    };

    // As wp_ajax_inline_save(): the row's level is its number of ancestors.
    let level = if info.hierarchical {
        posts
            .ancestors(PostRef::Id(PostId(post_id)))
            .map_or(0, |ancestors| ancestors.len())
    } else {
        0
    };

    let row = tables
        .build(&ListRequest {
            table: ListTable::Posts,
            screen_id: format!("edit-{post_type}"),
            query: query.0,
            parts: vec![ListPart::Row {
                id: post_id,
                level: Some(u32::try_from(level).unwrap_or(u32::MAX)),
            }],
        })
        .ok()
        .and_then(|mut parts| parts.0.remove("row"))
        .unwrap_or(Value::Null);
    answer(row)
}
