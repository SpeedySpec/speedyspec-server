//! `POST|PUT|PATCH comments/{id}`: the controller's `update_item()`, Quick Edit's and the Edit Comment page's save,
//! over `wp_admin_edit_comment()`: `wp_admin_prepare_comment_edit()` (the form's fields mapped to the comment's, a
//! changed parent checked, the date rebuilt when a part changed), then `wp_update_comment( $fields, true )`.
//!
//! The write is not wrapped in `WriteScope` (Ruling C3); its `WP_Error` is answered as the controller returns it,
//! unconverted, with status 400 when it has none.
//!
//! Patterns: Transaction Script ([`prepare_comment_edit`], [`edit_comment`], over `Comments`, `CommentWrites` and
//! `Options`); Value Object (the form, [`FormValues`]); Strategy (the answer through the screen's builder,
//! [`crate::answer::answer`]).

use std::collections::BTreeSet;

use indexmap::IndexMap;
use speedyspec_admin_content::errors::{internal, port_failed, require};
use speedyspec_admin_content::{
    ContentHelpers, ContentPorts, FormValue, FormValues, numeric_string, php_string,
};
use speedyspec_admin_contracts::{AdminCall, AdminError, AdminReply};
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::{hook_int, hook_truthy};
use speedyspec_operation_contracts::Value;
use speedyspec_php_serialize::semantics::{
    get, is_empty, isset, set, to_array, to_php_int, to_php_string,
};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_comments_contracts::{
    Comment, CommentStatus, CommentWriteError, CommentWrites, Comments,
};
use speedyspec_wp_hooks_contracts::HookValue;

use crate::answer::{AnswerArgs, answer, answer_args};
use crate::args::{CommentRoute, parse, request_screen};
use crate::permissions::{check_edit, check_screen_post, get_comment};
use crate::refused::{Refusal, status_or};

/// The edit's arguments, as `update_item()` reads them from the request (each sanitized by its schema).
#[derive(Clone, Debug, PartialEq)]
pub struct EditFields {
    pub author: String,
    pub email: String,
    pub url: String,
    pub content: String,
    /// `1`, `0` or `spam`, when sent.
    pub status: Option<String>,
    /// The `date` object, when sent: `aa`, `mm`, `jj`, `hh`, `mn`, `ss` and `hidden`.
    pub date: Option<Value>,
    /// The new parent, when sent (0 for none).
    pub parent: Option<u64>,
}

/// The edit's arguments, read and checked as the REST server does before the permission callback (`get_edit_args()`
/// and `get_answer_args()`): the four strings required (`rest_missing_callback_param`), `status` one of `1|0|spam`,
/// `date` an object of the form's parts (`rest_invalid_param`, a property outside them refused), `parent` an integer
/// from 0. `Err` is the reply.
pub fn edit_fields(p: &ContentPorts, call: &AdminCall) -> Result<EditFields, AdminReply> {
    let args = parse(p, call, CommentRoute::Edit)?;
    // `(string) $request[...]`: each is a required string by now.
    let text = |name: &str| args.get(name).map(php_string).unwrap_or_default();
    Ok(EditFields {
        author: text("author"),
        email: text("email"),
        url: text("url"),
        content: text("content"),
        status: args.get("status").map(php_string),
        date: args.get("date").cloned(),
        // `minimum` 0: never negative here.
        parent: args.int("parent").map(|parent| parent.unsigned_abs()),
    })
}

/// The date parts as `touch_time()` prints them, with the format each reads of the stored date.
const DATE_PARTS: [(&str, &str); 6] = [
    ("aa", "Y"),
    ("mm", "m"),
    ("jj", "d"),
    ("hh", "H"),
    ("mn", "i"),
    ("ss", "s"),
];

/// `$value[ $key ]` of an array value, unless it is `null` (`isset()`).
fn item<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value {
        Value::Map(map) => map.get(key).filter(|v| !matches!(v, Value::Null)),
        _ => None,
    }
}

/// The controller's `$fields`: the comment's ids, the `newcomment_*` fields and `content`, `comment_status` and
/// `comment_parent` when sent, and, when `date` is sent, each part (the stored date's, `mysql2date()`, for one not
/// sent) with its `hidden_` copy (all but `ss`; `date.hidden`'s, else the stored date's). Unslashed; the ids and
/// the parent are the controller's `(int)` casts, which [`edit_form_php`] keeps as integers.
pub fn comment_form(h: &dyn ContentHelpers, c: &Comment, f: &EditFields) -> FormValues {
    let mut fields: IndexMap<String, FormValue> = IndexMap::new();
    let mut put = |name: &str, value: String| {
        fields.insert(name.to_owned(), FormValue::Text(value));
    };
    put("comment_ID", c.id.to_string());
    put("comment_post_ID", c.post_id.to_string());
    put("newcomment_author", f.author.clone());
    put("newcomment_author_email", f.email.clone());
    put("newcomment_author_url", f.url.clone());
    put("content", f.content.clone());
    if let Some(status) = &f.status {
        put("comment_status", status.clone());
    }
    if let Some(parent) = f.parent {
        put("comment_parent", parent.to_string());
    }
    // `is_array( $request['date'] )`: the schema made any `date` sent an object.
    if let Some(date @ (Value::Map(_) | Value::List(_))) = &f.date {
        let hidden = item(date, "hidden").cloned().unwrap_or(Value::Null);
        for (part, format) in DATE_PARTS {
            let stored = h.mysql2date(format, &c.date, false);
            put(
                part,
                item(date, part).map_or_else(|| stored.clone(), php_string),
            );
            if part != "ss" {
                put(
                    &format!("hidden_{part}"),
                    item(&hidden, part).map_or(stored, php_string),
                );
            }
        }
    }
    FormValues(fields)
}

/// `wp_slash( $fields )` of the controller's fields: the strings slashed, the ids and the parent the integers the
/// controller cast them to.
pub fn edit_form_php(form: &FormValues) -> PhpValue {
    let mut items = to_array(form.slashed());
    for name in ["comment_ID", "comment_post_ID", "comment_parent"] {
        if let Some(value) = get(&items, name).map(to_php_int) {
            set(&mut items, name, PhpValue::Int(value));
        }
    }
    PhpValue::Array(items)
}

/// `get_option( $name )` read as PHP reads it (`read`: its truth, or `(int)`); a failed read is a port's failure.
fn option<T>(
    p: &ContentPorts,
    name: &str,
    read: impl FnOnce(&HookValue) -> T,
) -> Result<T, AdminError> {
    let value = p
        .options
        .get_option(name, None)
        .or_else(|_| port_failed(p))?;
    Ok(read(&value))
}

/// `get_comment( $id )`: `None` for an id that is not positive, as for a comment that does not exist.
fn read(p: &ContentPorts, comments: &dyn Comments, id: i64) -> Result<Option<Comment>, AdminError> {
    match u64::try_from(id) {
        Ok(id) if id > 0 => comments.get(id).or_else(|_| port_failed(p)),
        _ => Ok(None),
    }
}

/// `comment_parent_invalid` with `message`, the status the controller adds (400).
fn parent_invalid(p: &ContentPorts, message: &str) -> AdminError {
    error("comment_parent_invalid", p.helpers.translate(message), 400)
}

/// `wp_admin_prepare_comment_edit()`'s check of a changed parent, in its order: threading on, not the comment
/// itself, a parent of the same post and type that is neither spam nor in the Trash (approved, for an approved
/// comment), not one of the comment's replies, and the comment's subtree within `thread_comments_depth`.
fn check_parent(
    p: &ContentPorts,
    fields: &[(PhpKey, PhpValue)],
    comment_id: i64,
    comment_parent: i64,
) -> Result<(), AdminError> {
    let comments = require(&p.comments, "comments")?;
    let comments = comments.as_ref();
    let Some(comment) = read(p, comments, comment_id)? else {
        return Ok(());
    };
    if comment_parent == 0 || comment_parent == comment.parent as i64 {
        return Ok(());
    }
    if !option(p, "thread_comments", hook_truthy)? {
        return Err(parent_invalid(
            p,
            "The comment parent cannot be changed because threaded comments are disabled.",
        ));
    }
    if comment_parent == comment_id {
        return Err(parent_invalid(p, "A comment cannot be a reply to itself."));
    }

    let parent = read(p, comments, comment_parent)?;
    let parent_status = match &parent {
        Some(parent) => comments.status(parent.id).or_else(|_| port_failed(p))?,
        None => None,
    };
    // `$fields['comment_approved'] ?? $comment->comment_approved`, then `in_array( .., array( 1, '1', 'approve' ),
    // true )`.
    let comment_status = isset(fields, "comment_approved")
        .cloned()
        .unwrap_or_else(|| PhpValue::Str(comment.approved.clone().into_bytes()));
    let comment_is_approved = match &comment_status {
        PhpValue::Int(1) => true,
        PhpValue::Str(s) => s.as_slice() == b"1" || s.as_slice() == b"approve",
        _ => false,
    };
    let Some(parent) = parent.filter(|parent| {
        parent.post_id == comment.post_id
            && parent.comment_type == comment.comment_type
            && !matches!(
                parent_status,
                Some(CommentStatus::Spam | CommentStatus::Trash)
            )
            && (!comment_is_approved || parent_status == Some(CommentStatus::Approved))
    }) else {
        return Err(parent_invalid(p, "Invalid parent comment."));
    };

    // Walk up the new parent's ancestors to prevent creating a threading loop.
    let mut ancestors: BTreeSet<u64> = BTreeSet::new();
    let mut ancestor = Some(parent);
    let mut parent_depth: i64 = 1;
    while let Some(current) = ancestor.take() {
        if current.parent == 0 || ancestors.contains(&current.id) {
            break;
        }
        if current.parent as i64 == comment_id {
            return Err(parent_invalid(
                p,
                "A comment cannot be a reply to one of its own replies.",
            ));
        }
        ancestors.insert(current.id);
        parent_depth += 1;
        ancestor = read(p, comments, current.parent as i64)?;
    }

    let max_thread_depth = option(p, "thread_comments_depth", hook_int)?;
    if max_thread_depth != 0 {
        // The comment's replies move with it: measure the subtree's height a level at a time, stopping as soon as
        // it cannot fit (which also bounds the loop on a stored cycle).
        let mut subtree_height: i64 = 1;
        let mut level_ids = vec![comment_id];
        while !level_ids.is_empty() && parent_depth + subtree_height <= max_thread_depth {
            let query = PhpValue::Array(vec![
                (
                    PhpKey::Str(b"parent__in".to_vec()),
                    PhpValue::Array(
                        level_ids
                            .iter()
                            .enumerate()
                            .map(|(i, id)| (PhpKey::Int(i as i64), PhpValue::Int(*id)))
                            .collect(),
                    ),
                ),
                (
                    PhpKey::Str(b"status".to_vec()),
                    PhpValue::Str(b"any".to_vec()),
                ),
                (
                    PhpKey::Str(b"orderby".to_vec()),
                    PhpValue::Str(b"none".to_vec()),
                ),
            ]);
            level_ids = comments
                .ids(query)
                .or_else(|_| port_failed(p))?
                .into_iter()
                .map(|id| id as i64)
                .collect();
            if !level_ids.is_empty() {
                subtree_height += 1;
            }
        }
        if parent_depth + subtree_height > max_thread_depth {
            return Err(parent_invalid(
                p,
                "The comment cannot be moved there because it or its replies would exceed the maximum threading \
                 depth.",
            ));
        }
    }
    Ok(())
}

/// A number read from a date part as PHP's arithmetic reads a string: its numeric value, else its leading numeric
/// part ("A non-numeric value" warning); `None` where PHP throws (`TypeError`, no numeric part).
fn number(text: &str) -> Option<PhpValue> {
    let whitespace = [' ', '\t', '\n', '\r', '\x0b', '\x0c'];
    let numeric = if numeric_string(text).is_some() {
        text.trim_matches(whitespace)
    } else {
        let trimmed = text.trim_start_matches(whitespace);
        (1..=trimmed.len())
            .rev()
            .filter(|end| trimmed.is_char_boundary(*end))
            .map(|end| &trimmed[..end])
            .find(|prefix| numeric_string(prefix).is_some())?
    };
    match numeric.parse::<i64>() {
        Ok(i) => Some(PhpValue::Int(i)),
        Err(_) => numeric_string(numeric).map(PhpValue::Float),
    }
}

/// `$part > $max`, as PHP 8 compares a value with an integer: a numeric string numerically, any other string with
/// the integer's digits, byte by byte.
fn greater(value: &PhpValue, max: i64) -> bool {
    match value {
        PhpValue::Str(bytes) => {
            let text = String::from_utf8_lossy(bytes);
            match numeric_string(&text) {
                Some(n) => n > max as f64,
                None => bytes.as_slice() > max.to_string().as_bytes(),
            }
        }
        PhpValue::Int(i) => *i > max,
        PhpValue::Float(f) => *f > max as f64,
        // `null > 31`, `true > 31`: as booleans, never greater than a non-zero integer's `true`.
        PhpValue::Null | PhpValue::Bool(_) => false,
        other => to_php_int(other) > max,
    }
}

/// `( $part > $max ) ? $part - $minus : $part` (`$minus` `None`: `$max` itself, the day's rule), as PHP writes the
/// result into the date. `None` where PHP throws.
fn clamp(value: Option<&PhpValue>, max: i64, minus: Option<i64>) -> Option<String> {
    let value = value.cloned().unwrap_or(PhpValue::Null);
    if !greater(&value, max) {
        return Some(String::from_utf8_lossy(&to_php_string(&value)).into_owned());
    }
    let Some(minus) = minus else {
        return Some(max.to_string());
    };
    let n = match &value {
        PhpValue::Str(bytes) => number(&String::from_utf8_lossy(bytes))?,
        other => other.clone(),
    };
    let result = match n {
        PhpValue::Int(i) => PhpValue::Int(i - minus),
        PhpValue::Float(f) => PhpValue::Float(f - minus as f64),
        other => PhpValue::Int(to_php_int(&other) - minus),
    };
    Some(String::from_utf8_lossy(&to_php_string(&result)).into_owned())
}

/// `wp_admin_prepare_comment_edit( $fields )`: the fields of the form (slashed, with `comment_ID`) prepared for
/// `wp_update_comment()`.
///
/// - `newcomment_author`, `newcomment_author_email`, `newcomment_author_url`, `comment_status` and `content` are
///   copied to `comment_author`, `comment_author_email`, `comment_author_url`, `comment_approved` and
///   `comment_content`; `comment_ID` is made an integer.
/// - A `comment_parent` is made an integer; a changed one is checked ([`check_parent`]), each refusal 400
///   `comment_parent_invalid`.
/// - When a date part (`aa`, `mm`, `jj`, `hh`, `mn`) differs from its non-empty `hidden_` value, `edit_date` is set
///   and the parts make `comment_date`, the day capped at 31 and the hour, minute and second over their range
///   wrapped once (`$hh - 24`, an integer: `25` makes `1`).
pub fn prepare_comment_edit(p: &ContentPorts, form: PhpValue) -> Result<PhpValue, AdminError> {
    let mut fields = to_array(form);
    for (from, to) in [
        ("newcomment_author", "comment_author"),
        ("newcomment_author_email", "comment_author_email"),
        ("newcomment_author_url", "comment_author_url"),
        ("comment_status", "comment_approved"),
        ("content", "comment_content"),
    ] {
        if let Some(value) = isset(&fields, from).cloned() {
            set(&mut fields, to, value);
        }
    }
    if let Some(id) = isset(&fields, "comment_ID").map(to_php_int) {
        set(&mut fields, "comment_ID", PhpValue::Int(id));
    }

    if let Some(comment_parent) = isset(&fields, "comment_parent").map(to_php_int) {
        let comment_id = get(&fields, "comment_ID").map_or(0, to_php_int);
        set(&mut fields, "comment_parent", PhpValue::Int(comment_parent));
        check_parent(p, &fields, comment_id, comment_parent)?;
    }

    let changed = ["aa", "mm", "jj", "hh", "mn"].iter().any(|unit| {
        get(&fields, &format!("hidden_{unit}"))
            .is_some_and(|hidden| !is_empty(hidden) && get(&fields, unit) != Some(hidden))
    });
    if changed {
        set(&mut fields, "edit_date", PhpValue::Str(b"1".to_vec()));
    }

    if get(&fields, "edit_date").is_some_and(|edit| !is_empty(edit)) {
        let text = |name: &str| {
            get(&fields, name)
                .map(|v| String::from_utf8_lossy(&to_php_string(v)).into_owned())
                .unwrap_or_default()
        };
        // Unreachable from the route (its parts are strings or integers); PHP would throw a `TypeError` on a part
        // over its range with no numeric value.
        let (Some(jj), Some(hh), Some(mn), Some(ss)) = (
            clamp(get(&fields, "jj"), 31, None),
            clamp(get(&fields, "hh"), 23, Some(24)),
            clamp(get(&fields, "mn"), 59, Some(60)),
            clamp(get(&fields, "ss"), 59, Some(60)),
        ) else {
            return Err(internal(p));
        };
        let date = format!("{}-{}-{jj} {hh}:{mn}:{ss}", text("aa"), text("mm"));
        set(
            &mut fields,
            "comment_date",
            PhpValue::Str(date.into_bytes()),
        );
    }

    Ok(PhpValue::Array(fields))
}

/// `wp_admin_edit_comment( $fields )`: [`prepare_comment_edit`], then `wp_update_comment( $prepared, true )`, which
/// answers 0 or 1. A `WP_Error` (the parent's, or the update's) answers its code and message unconverted, with status 400 when
/// it has none; a write that cannot run is a port's failure.
pub fn edit_comment(
    p: &ContentPorts,
    w: &dyn CommentWrites,
    form: PhpValue,
) -> Result<u8, Refusal> {
    let prepared = prepare_comment_edit(p, form)?;
    match w.update(prepared) {
        Ok(updated) => Ok(updated),
        Err(CommentWriteError::Refused {
            code,
            message,
            status,
            data,
        }) => Err(status_or(&code, message, &data, status, 400)),
        Err(_) => Ok(port_failed(p)?),
    }
}

/// `comments/{id}` POST, PUT, PATCH: the arguments ([`edit_fields`]), `update_item_permissions_check()` (401, 404,
/// 403 `rest_cannot_edit`; with `comments` unbound 401, 403, then 501), the comment writes (501 area `comments`),
/// the comment read again and `check_screen_post()` (400 `rest_comment_post_trashed` on the `comment` and
/// `comment-moderate` screens), Quick Edit's refusal of an empty content (400 `rest_comment_content_invalid`, every
/// screen but `comment`), then the edit and the screen's answer, `changed` when one row was updated, action
/// `edit`, 200.
pub(crate) fn update_item(p: &ContentPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let fields = match edit_fields(p, call) {
        Ok(fields) => fields,
        Err(reply) => return Ok(reply),
    };
    check_edit(p, call)?;

    // Every port the edit calls, before anything changes (`check_edit()` needed `Comments` already).
    let writes = require(&p.comment_writes, "comments")?;

    // `update_item()` reads the comment again, as the permission callback did.
    let comment = get_comment(p, call)?;
    let screen = request_screen(call);
    check_screen_post(p, screen, &comment)?;

    // As `wp_ajax_edit_comment()`; the Edit Comment page (`editedcomment`) saves an empty content.
    if fields.content.is_empty() && screen != "comment" {
        return Err(error(
            "rest_comment_content_invalid",
            p.helpers.translate("Please type your comment text."),
            400,
        ));
    }

    let form = comment_form(p.helpers.as_ref(), &comment, &fields);
    let updated = match edit_comment(p, writes.as_ref(), edit_form_php(&form)) {
        Ok(updated) => updated,
        Err(refusal) => return refusal.answer(),
    };

    let (_, list, referer) = answer_args(call);
    let body = answer(
        p,
        call,
        AnswerArgs {
            id: comment.id,
            post_id: comment.post_id,
            changed: updated == 1,
            action: "edit".to_owned(),
            list,
            parent_id: 0,
            referer,
        },
    )?;
    Ok(AdminReply::ok(body))
}
