//! post.php's post callbacks and rules (WordPress 7.2-RC2), native: whether a post is publicly viewable or
//! embeddable, whether the block editor edits a post or a post type, the `post_updated` callbacks that keep
//! `_wp_old_slug` and `_wp_old_date` (their rule is `speedyspec_wp_posts::old_value_changes`), the post meta
//! `init` registers, and `wp_untrash_post_set_previous_status()`.
//!
//! Each reads the post and its type through the functions WordPress calls, which are native too, so a plugin that
//! replaces one sees the same calls stock makes.

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_posts::{OldValueChange, UpdatedPost, old_value_changes};

use crate::adapters::truthy;
use crate::codec::{copy_php, helper, object_vars, php, property, to_php};
use crate::registry::{Native, R, a, thrown};

/// `$object->$name`, `null` when it has none.
fn prop(object: &Value, name: &str) -> Result<Value, NativeError> {
    let vars = object_vars(object).map_err(thrown)?;
    Ok(property(&vars, name).cloned().unwrap_or(Value::Null))
}

fn call(name: &str, args: &[Value]) -> R {
    php(name, args).map_err(thrown)
}

fn text(t: &str) -> Value {
    Value::Str(t.into())
}

/// `is_post_publicly_viewable( $post = null )` (post.php 2457-2469).
fn is_post_publicly_viewable(x: &[Value]) -> R {
    let post = call("get_post", &[a(x, 0)])?;
    if !truthy(&post) {
        return Ok(Value::Bool(false));
    }
    let post_type = call("get_post_type", std::slice::from_ref(&post))?;
    let status = call("get_post_status", &[post])?;
    Ok(Value::Bool(
        truthy(&call("is_post_type_viewable", &[post_type])?)
            && truthy(&call("is_post_status_viewable", &[status])?),
    ))
}

/// `is_post_embeddable( $post = null )` (post.php 2481-2507).
fn is_post_embeddable(x: &[Value]) -> R {
    let post = call("get_post", &[a(x, 0)])?;
    if !truthy(&post) {
        return Ok(Value::Bool(false));
    }
    let post_type = call("get_post_type_object", &[prop(&post, "post_type")?])?;
    if !truthy(&post_type) {
        return Ok(Value::Bool(false));
    }
    let embeddable = prop(&post_type, "embeddable")?;
    call(
        "apply_filters",
        &[text("is_post_embeddable"), embeddable, post],
    )
}

/// `use_block_editor_for_post( $post )` (post.php 8605-8641): the meta box loader asks for the referer check and
/// answers `false`.
fn use_block_editor_for_post(x: &[Value]) -> R {
    let post = call("get_post", &[a(x, 0)])?;
    if !truthy(&post) {
        return Ok(Value::Bool(false));
    }
    if truthy(&call("is_admin", &[])?) && truthy(&helper("meta_box_loader", &[]).map_err(thrown)?) {
        crate::read::reading()?
            .referer
            .check("meta-box-loader", "meta-box-loader-nonce")?;
        return Ok(Value::Bool(false));
    }
    let editor = call(
        "use_block_editor_for_post_type",
        &[prop(&post, "post_type")?],
    )?;
    call(
        "apply_filters",
        &[text("use_block_editor_for_post"), editor, post],
    )
}

/// `use_block_editor_for_post_type( $post_type )` (post.php 8655-8681).
fn use_block_editor_for_post_type(x: &[Value]) -> R {
    let post_type = a(x, 0);
    if !truthy(&call("post_type_exists", std::slice::from_ref(&post_type))?)
        || !truthy(&call(
            "post_type_supports",
            &[post_type.clone(), text("editor")],
        )?)
    {
        return Ok(Value::Bool(false));
    }
    let object = call("get_post_type_object", std::slice::from_ref(&post_type))?;
    if truthy(&object) && !truthy(&prop(&object, "show_in_rest")?) {
        return Ok(Value::Bool(false));
    }
    call(
        "apply_filters",
        &[
            text("use_block_editor_for_post_type"),
            Value::Bool(true),
            post_type,
        ],
    )
}

/// `$post_id`'s kept values of `key` changed by the rule, given the new and previous value and the post.
fn keep_old_value(
    post_id: &Value,
    post: &Value,
    key: &str,
    new: &PhpValue,
    previous: &PhpValue,
) -> Result<(), NativeError> {
    let copy = |v: Value| copy_php(&v).map_err(thrown);
    let status = copy(prop(post, "post_status")?)?;
    let post_type = copy(prop(post, "post_type")?)?;
    let updated = UpdatedPost {
        status: &status,
        post_type: &post_type,
    };
    let type_value = to_php(&post_type).map_err(thrown)?;
    let changes = old_value_changes(
        new,
        previous,
        &updated,
        || Ok(truthy(&call("is_post_type_hierarchical", &[type_value])?)),
        || {
            let kept = copy(call("get_post_meta", &[post_id.clone(), text(key)])?)?;
            Ok::<_, NativeError>(match kept {
                PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
                PhpValue::Null => Vec::new(),
                other => vec![other],
            })
        },
    )?;
    for change in changes {
        let (function, value) = match change {
            OldValueChange::Add(value) => ("add_post_meta", value),
            OldValueChange::Delete(value) => ("delete_post_meta", value),
        };
        let value = to_php(&value).map_err(thrown)?;
        call(function, &[post_id.clone(), text(key), value])?;
    }
    Ok(())
}

/// `wp_check_for_changed_slugs( $post_id, $post, $post_before )` (post.php 7809-7843).
fn wp_check_for_changed_slugs(x: &[Value]) -> R {
    let (post, before) = (a(x, 1), a(x, 2));
    let name = |object: &Value| copy_php(&prop(object, "post_name")?).map_err(thrown);
    keep_old_value(
        &a(x, 0),
        &post,
        "_wp_old_slug",
        &name(&post)?,
        &name(&before)?,
    )?;
    Ok(Value::Null)
}

/// `wp_check_for_changed_dates( $post_id, $post, $post_before )` (post.php 7855-7890): the days compared are
/// `gmdate( 'Y-m-d', strtotime( $post->post_date ) )`.
fn wp_check_for_changed_dates(x: &[Value]) -> R {
    let (post, before) = (a(x, 1), a(x, 2));
    let day = |object: &Value| -> Result<PhpValue, NativeError> {
        let time = call("strtotime", &[prop(object, "post_date")?])?;
        copy_php(&call("gmdate", &[text("Y-m-d"), time])?).map_err(thrown)
    };
    keep_old_value(
        &a(x, 0),
        &post,
        "_wp_old_date",
        &day(&post)?,
        &day(&before)?,
    )?;
    Ok(Value::Null)
}

/// `wp_create_initial_post_meta()` (post.php 8920-8937): the post meta `init` registers.
fn wp_create_initial_post_meta(_: &[Value]) -> R {
    let s = |t: &str| PhpValue::Str(t.as_bytes().to_vec());
    let k = |t: &str| PhpKey::Str(t.as_bytes().to_vec());
    let list = |items: &[&str]| {
        PhpValue::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, t)| (PhpKey::Int(i as i64), s(t)))
                .collect(),
        )
    };
    let args = PhpValue::Array(vec![
        (k("sanitize_callback"), s("sanitize_text_field")),
        (k("single"), PhpValue::Bool(true)),
        (k("type"), s("string")),
        (
            k("show_in_rest"),
            PhpValue::Array(vec![(
                k("schema"),
                PhpValue::Array(vec![
                    (k("type"), s("string")),
                    (k("enum"), list(&["partial", "unsynced"])),
                ]),
            )]),
        ),
    ]);
    let args = to_php(&args).map_err(thrown)?;
    call(
        "register_post_meta",
        &[text("wp_block"), text("wp_pattern_sync_status"), args],
    )?;
    Ok(Value::Null)
}

/// `wp_untrash_post_set_previous_status( $new_status, $post_id, $previous_status )` (post.php 8954-8956).
fn wp_untrash_post_set_previous_status(x: &[Value]) -> R {
    Ok(a(x, 2))
}

pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("is_post_publicly_viewable", is_post_publicly_viewable),
    ("is_post_embeddable", is_post_embeddable),
    ("use_block_editor_for_post", use_block_editor_for_post),
    (
        "use_block_editor_for_post_type",
        use_block_editor_for_post_type,
    ),
    ("wp_check_for_changed_slugs", wp_check_for_changed_slugs),
    ("wp_check_for_changed_dates", wp_check_for_changed_dates),
    ("wp_create_initial_post_meta", wp_create_initial_post_meta),
    (
        "wp_untrash_post_set_previous_status",
        wp_untrash_post_set_previous_status,
    ),
];
