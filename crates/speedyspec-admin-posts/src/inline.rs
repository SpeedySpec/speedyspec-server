//! `POST posts/{id}/inline`: Quick Edit, as `WP_REST_Admin_Posts_Controller::inline_item()` saves a post
//! (`wp_admin_inline_save_post()`, with `_wp_admin_inline_save_data()`'s checks and preparation) and answers its row for
//! the request's `screen` (`wp_admin_post_answer()`).
//!
//! The order is the reference's: the arguments (the REST server's validation, `validate_screen` firing
//! `wp_admin_post_answer_builders`), the permission check (401, 404, 403), the areas the save needs (501), then the
//! save inside `_wp_admin_without_posted_body()` and `edit_post()` inside `_wp_admin_die_as_error()`.
//!
//! Patterns: Transaction Script (`inline_save_post`, `inline_save_data`, after the reference functions); Template
//! Method (the write brackets, `WriteScope::without_posted_body` and `DieCapture::run`); Strategy (the answer builder
//! per screen, `AnswerBuilders`).

use speedyspec_admin::text::{rest_text_error, sprintf};
use speedyspec_admin_content::errors::{
    checked, failed, internal, require, run_without_posted_body,
};
use speedyspec_admin_content::{
    ArgSpec, ArgType, ContentPorts, ContentPortsFactory, FormValue, FormValues, form_values,
    parse_args, screen_validator, wp_slash,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminError, AdminReply, AnswerFamily, BuiltAnswer, CoreBuilder, PlainRouteHandler,
};
use speedyspec_admin_shell::errors::error;
use speedyspec_admin_shell::truthy;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_posts_contracts::{EditRefused, Filter, PostId, PostParent, PostRef};
use speedyspec_wp_users_contracts::UserField;

use crate::kept_fields::{INLINE_FIELDS, has, inline_kept_fields, php_value, set};
use crate::list_answer::posts_list_answer;
use crate::permissions::check_inline;

/// The core builders of the post answers (`wp_admin_post_answer_builders()`'s defaults).
pub(crate) const CORE_POST_BUILDERS: [CoreBuilder; 1] = [CoreBuilder {
    screen: "edit-posts",
    function: "wp_admin_posts_list_answer",
}];

/// The fields `form_values()` keeps as arrays.
const ARRAY_FIELDS: [&str; 2] = ["post_category", "tax_input"];

/// The route's handler.
pub(crate) struct Inline {
    pub(crate) ports: ContentPortsFactory,
}

impl Inline {
    fn specs() -> Vec<ArgSpec> {
        vec![
            ArgSpec::new("id", ArgType::Integer),
            ArgSpec::new("fields", ArgType::Object).required(),
            ArgSpec::new("screen", ArgType::String)
                .default(Value::from("edit-posts"))
                .validate(screen_validator(AnswerFamily::Post, &CORE_POST_BUILDERS)),
            ArgSpec::new("list", ArgType::Object).default(Value::List(Vec::new())),
        ]
    }
}

impl PlainRouteHandler for Inline {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let p = (self.ports)();
        let args = match parse_args(&p, call, &Self::specs()) {
            Ok(args) => args,
            Err(reply) => return Ok(reply),
        };
        let user = call.user;
        let id = args.int("id").unwrap_or(0);
        check_inline(&p, user, id)?;

        // Every area the save calls, before it changes anything.
        let posts = require(&p.posts, "posts")?;
        require(&p.post_editing, "post-editing")?;
        require(&p.post_locks, "post-editing")?;
        require(&p.taxonomies, "terms")?;
        require(&p.users, "users")?;

        // As inline_item(): the post, the form's values and the kept fields before the write, so the hooks the kept
        // fields fire run with the request as it came; only the save runs without the posted body.
        let post = u64::try_from(id)
            .ok()
            .filter(|id| *id > 0)
            .map(|id| posts.get(PostRef::Id(PostId(id)), Filter::Raw))
            .transpose()
            .or_else(|_| checked(&p, Err(internal(&p))))?
            .flatten()
            .ok_or_else(|| {
                error(
                    "rest_post_invalid_id",
                    p.helpers.translate("Invalid post ID."),
                    404,
                )
            })?;
        let fields = args.get("fields").cloned().unwrap_or(Value::Null);
        let given =
            form_values(&fields, &INLINE_FIELDS, &ARRAY_FIELDS).map_err(|shape| shape.error(&p))?;
        let kept = inline_kept_fields(&p, user, &post, given)?.slashed_values();
        let post_id = i64::try_from(post.id.0).unwrap_or(i64::MAX);
        let saved = run_without_posted_body(&p, &mut || {
            inline_save_post(&p, user, post_id, kept.clone()).map(Value::Int)
        })?;
        let saved = match saved {
            Value::Int(id) => id,
            _ => 0,
        };

        let screen = args.str("screen").unwrap_or("edit-posts").to_owned();
        let list = match args.get("list") {
            Some(list @ (Value::List(_) | Value::Map(_))) => list.clone(),
            _ => Value::List(Vec::new()),
        };
        let built = p.answers.build(
            AnswerFamily::Post,
            &CORE_POST_BUILDERS,
            &screen,
            "wp_admin_posts_list_answer",
            &Value::map([("id", Value::Int(saved)), ("list", list.clone())]),
        )?;
        Ok(AdminReply::ok(match built {
            BuiltAnswer::Core(_) => posts_list_answer(&p, user, saved, &list),
            BuiltAnswer::Plugin(answer) => answer,
        }))
    }
}

/// `wp_admin_inline_save_post( $post_id, $fields )` as the route answers it: `fields` (slashed, as `$_POST` is)
/// checked and prepared ([`inline_save_data`]), `edit_date` added when all six date fields are given, then
/// `edit_post()` inside the die capture. A die answers `admin_inline_save_refused` with its status when it is an error
/// status (400 otherwise); an error `edit_post()` gives answers its own code (400 when it has no status). Every
/// refusal's message is made text once, as `_wp_admin_rest_text_error()` does in the controller.
pub(crate) fn inline_save_post(
    p: &ContentPorts,
    user: Option<u64>,
    post_id: i64,
    fields: FormValues,
) -> Result<i64, AdminError> {
    let mut data = fields;
    inline_save_data(p, user, post_id, &mut data)?;

    let dates = ["aa", "mm", "jj", "hh", "mn", "ss"];
    if !has(&data, "edit_date") && dates.iter().all(|part| has(&data, part)) {
        // As inline-edit-post.js sends it with every save.
        set(&mut data, "edit_date", "true");
    }

    let editing = require(&p.post_editing, "post-editing")?;
    let posted = data.to_php();
    // Inside, the refusals are the WP_Errors the reference returns (a die's message with its tags stripped, as
    // _wp_admin_die_as_error() leaves it); the one text pass is applied to whatever comes out, the capture's own die
    // included.
    let saved = p
        .die_capture
        .run(
            "admin_inline_save_refused",
            400,
            &mut || match editing.edit_post(posted.clone()) {
                Ok(id) => Ok(Value::Int(id)),
                Err(EditRefused::Died { message, status }) => Err(AdminError::Handler {
                    code: "admin_inline_save_refused".to_owned(),
                    message: p.helpers.strip_all_tags(&message),
                    status: if status >= 400 { status } else { 400 },
                }),
                Err(EditRefused::Error {
                    code,
                    message,
                    status,
                }) => Err(AdminError::Handler {
                    code,
                    message,
                    status: status.unwrap_or(400),
                }),
            },
        )
        .map_err(|refused| text_error(p, refused))?;
    Ok(match saved {
        Value::Int(id) => id,
        _ => 0,
    })
}

/// `_wp_admin_inline_save_data( $post_id, $data )`: the user may edit the post (`edit_page` for a page), no one else
/// holds its lock, it exists; then `data` (slashed) is prepared in place as `wp_ajax_inline_save()` prepares `$_POST`.
pub(crate) fn inline_save_data(
    p: &ContentPorts,
    user: Option<u64>,
    post_id: i64,
    data: &mut FormValues,
) -> Result<(), AdminError> {
    let posts = require(&p.posts, "posts")?;
    let editing = require(&p.post_editing, "post-editing")?;
    let locks = require(&p.post_locks, "post-editing")?;
    let taxonomies = require(&p.taxonomies, "terms")?;
    let users = require(&p.users, "users")?;
    let reference = || PostRef::Id(PostId(u64::try_from(post_id).unwrap_or(0)));

    let post_type = match data.get("post_type") {
        Some(FormValue::Text(post_type)) => post_type.clone(),
        _ => posts
            .post_type(reference())
            .or_else(|_| checked(p, Err(internal(p))))?
            .map(|name| name.as_str().to_owned())
            .unwrap_or_default(),
    };
    let page = post_type == "page";

    let (capability, refusal) = if page {
        ("edit_page", "Sorry, you are not allowed to edit this page.")
    } else {
        ("edit_post", "Sorry, you are not allowed to edit this post.")
    };
    if !p.identity.can(user, capability, &[Value::Int(post_id)]) {
        return Err(text_error(
            p,
            error(
                "admin_inline_save_forbidden",
                p.helpers.translate(refusal),
                403,
            ),
        ));
    }

    if let Some(holder) = locks
        .check(post_id)
        .or_else(|_| checked(p, Err(internal(p))))?
    {
        let name = match users
            .user_by(UserField::Id, holder.to_string().as_bytes())
            .or_else(|_| checked(p, Err(internal(p))))?
        {
            Some(last) => String::from_utf8_lossy(&last.display_name).into_owned(),
            None => p.helpers.translate("Someone"),
        };
        let template = p.helpers.translate(if page {
            "Saving is disabled: %s is currently editing this page."
        } else {
            "Saving is disabled: %s is currently editing this post."
        });
        let message = sprintf(&template, &[&p.helpers.esc_html(&name)]);
        return Err(rest_text_error(
            p.helpers.as_ref(),
            "admin_inline_save_locked",
            &message,
            Some(409),
        ));
    }

    let post = posts
        .get(reference(), Filter::Raw)
        .or_else(|_| checked(p, Err(internal(p))))?
        .ok_or_else(|| {
            text_error(
                p,
                error(
                    "admin_inline_save_missing",
                    p.helpers.translate("Invalid post ID."),
                    404,
                ),
            )
        })?;

    let given_id = match data.get("post_ID") {
        Some(FormValue::Text(id)) => id.trim().parse::<i64>().ok(),
        _ => None,
    };
    if given_id != Some(post_id) {
        set(data, "post_ID", &post_id.to_string());
    }

    // Since it's coming from the database.
    let slashed = |bytes: &[u8]| wp_slash(&String::from_utf8_lossy(bytes));
    set(data, "content", &slashed(&post.content));
    set(data, "excerpt", &slashed(&post.excerpt));

    // Rename.
    set(data, "user_ID", &p.helpers.current_user_id().to_string());

    if let Some(parent) = data.get("post_parent").cloned() {
        data.0.insert("parent_id".to_owned(), parent);
    }

    // Status.
    if matches!(data.get("keep_private"), Some(FormValue::Text(v)) if v == "private") {
        set(data, "visibility", "private");
        set(data, "post_status", "private");
    } else if let Some(status) = data.get("_status").cloned() {
        data.0.insert("post_status".to_owned(), status);
    }

    for field in ["comment_status", "ping_status"] {
        if empty(data.get(field)) {
            set(data, field, "closed");
        }
    }

    // Exclude terms from taxonomies that are not supposed to appear in Quick Edit.
    if !empty(data.get("tax_input")) {
        let names: Vec<String> = match data.get("tax_input") {
            Some(FormValue::Map(map)) => map.keys().cloned().collect(),
            Some(FormValue::List(items)) => (0..items.len()).map(|i| i.to_string()).collect(),
            _ => Vec::new(),
        };
        for taxonomy in names {
            let switch = taxonomies
                .taxonomy(taxonomy.as_bytes())
                .or_else(|_| checked(p, Err(internal(p))))?
                .map_or(Value::Null, |object| {
                    php_value(&object.state.show_in_quick_edit)
                });
            let shown = p
                .hooks
                .apply_filters(
                    "quick_edit_show_taxonomy",
                    &[
                        switch,
                        Value::from(taxonomy.as_str()),
                        Value::from(post.post_type.as_str()),
                    ],
                )
                .map_err(|failure| failed(p, failure))?;
            if !truthy(&shown) {
                unset_tax_input(data, &taxonomy);
            }
        }
    }

    // Hack: wp_unique_post_slug() doesn't work for drafts, so we will fake that our post is published. (`form_values()`
    // makes `post_name` a string.)
    if let Some(FormValue::Text(name)) = data.get("post_name").cloned()
        && !empty_text(&name)
        && matches!(post.status.as_str(), "draft" | "pending")
    {
        let parent = match post.parent {
            PostParent::Int(parent) => parent,
            PostParent::Null => 0,
        };
        let unique = editing
            .unique_post_slug(&name, post_id, "publish", post.post_type.as_str(), parent)
            .or_else(|_| checked(p, Err(internal(p))))?;
        set(data, "post_name", &unique);
    }

    Ok(())
}

/// `_wp_admin_rest_text_error( $error )` over a refusal of the save: its message made text (tags stripped, entities
/// decoded), its status kept. Anything that is not a `WP_Error` of the save (an unbound area) passes as it is.
fn text_error(p: &ContentPorts, refused: AdminError) -> AdminError {
    match refused {
        AdminError::Handler {
            code,
            message,
            status,
        } => rest_text_error(p.helpers.as_ref(), &code, &message, Some(status)),
        other => other,
    }
}

/// `unset( $data['tax_input'][ $taxonomy ] )`: a list loses its order of keys, as PHP's would.
fn unset_tax_input(data: &mut FormValues, taxonomy: &str) {
    let Some(tax_input) = data.0.get_mut("tax_input") else {
        return;
    };
    match tax_input {
        FormValue::Map(map) => {
            map.shift_remove(taxonomy);
        }
        FormValue::List(items) => {
            let map = items
                .drain(..)
                .enumerate()
                .map(|(i, item)| (i.to_string(), item))
                .filter(|(key, _)| key != taxonomy)
                .collect();
            *tax_input = FormValue::Map(map);
        }
        FormValue::Text(_) => {}
    }
}

/// PHP's `empty()` of a form value.
fn empty(value: Option<&FormValue>) -> bool {
    match value {
        None => true,
        Some(FormValue::Text(text)) => empty_text(text),
        Some(FormValue::List(items)) => items.is_empty(),
        Some(FormValue::Map(map)) => map.is_empty(),
    }
}

/// PHP's `empty()` of a string.
fn empty_text(text: &str) -> bool {
    text.is_empty() || text == "0"
}
