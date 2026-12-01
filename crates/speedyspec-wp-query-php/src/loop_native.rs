//! The native functions of `WP_Query`'s loop, comment loop, postdata, conditionals that take arguments, constructor
//! and magic methods, under [`NATIVE`](crate::NATIVE) with the `query_` prefix, each given the `WP_Query` object
//! first.
//!
//! Each maps only the properties its body reads and writes ([`crate::field_mask`], the rules' lists), runs
//! WordPress's method body ([`QueryLoopApi`]'s `*_with`) over that state with the object's `$this` (an exact
//! `WP_Query`'s every step in Rust, a subclass's `$this->` steps called on it), and writes back what changed, also
//! when the body failed. A hook given `$this` (`loop_start`, `loop_end`, `loop_no_results`, `the_post`) sees the
//! masked properties as the body holds them and every other one as the object holds it; what a callback changes
//! outside the mask stays on the object, since a masked native never writes it.
//!
//! `query_construct( $q, $query )` and `query_magic_call( $q, $name, $arguments )` take their arguments unconverted:
//! `__construct()` hands the caller's own `$query` to `$this->query()` (its references kept, as `query_query()`
//! does), and `__call()` spreads the caller's own `$arguments`. `query_magic_get()`, `query_magic_isset()` and
//! `query_magic_call()` are PHP's mechanics, not WordPress's rules: they check `compat_fields` and
//! `compat_methods` strictly, as RC2's `in_array( …, true )` does, and read the property or call the method in
//! `WP_Query`'s scope.
//!
//! Phase 4's bodies are one line each, for example `return N\query_have_posts( $this );`,
//! `N\query_the_post( $this );`, `return N\query_is_page( $this, $page );` and `return N\query_magic_get( $this,
//! $name );`.

use speedyspec_php::native::Args;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::is_empty;
use speedyspec_wp_query::{QueryLoopApi, QueryThis};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::codec::{helper_untouched, string};
use crate::field_mask::{self, FieldMask};
use crate::native::{Native, R, a, object, shared, thrown};
use crate::query_native::{UntouchedNative, converted, optional, php_in, php_out, run_on};
use crate::query_this::Argument;

/// The loop, postdata, conditional and magic natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, Native); 26] = [
    ("query_next_post", query_next_post),
    ("query_the_post", query_the_post),
    ("query_have_posts", query_have_posts),
    ("query_rewind_posts", query_rewind_posts),
    ("query_next_comment", query_next_comment),
    ("query_the_comment", query_the_comment),
    ("query_have_comments", query_have_comments),
    ("query_rewind_comments", query_rewind_comments),
    ("query_setup_postdata", query_setup_postdata),
    ("query_generate_postdata", query_generate_postdata),
    ("query_reset_postdata", query_reset_postdata),
    ("query_magic_get", query_magic_get),
    ("query_magic_isset", query_magic_isset),
    ("query_is_post_type_archive", query_is_post_type_archive),
    ("query_is_attachment", query_is_attachment),
    ("query_is_author", query_is_author),
    ("query_is_category", query_is_category),
    ("query_is_tag", query_is_tag),
    ("query_is_tax", query_is_tax),
    ("query_is_feed", query_is_feed),
    ("query_is_front_page", query_is_front_page),
    ("query_is_privacy_policy", query_is_privacy_policy),
    ("query_is_page", query_is_page),
    ("query_is_single", query_is_single),
    ("query_is_singular", query_is_singular),
    ("query_is_comments_popup", query_is_comments_popup),
];

/// The natives that take an argument as PHP holds it.
pub(crate) const UNTOUCHED_NATIVES: [(&str, UntouchedNative); 2] = [
    ("query_construct", query_construct),
    ("query_magic_call", query_magic_call),
];

/// Runs `body` over the properties `mask` maps of `object`, with its `$this`, then writes back what changed.
pub(crate) fn on_masked<T>(
    object: &Value,
    mask: FieldMask,
    body: impl FnOnce(&QueryLoopApi, &dyn QueryThis, &mut QueryState) -> Result<T, QueryError>,
) -> Result<T, speedyspec_php::native::NativeError> {
    let shared = shared()?;
    run_on(
        &shared.surface,
        object,
        Some(mask),
        &mut PhpValue::Null,
        None,
        None,
        |surface, this, state, _| body(surface, this, state),
    )
    .map_err(thrown)?
    .settle()
}

fn query_next_post(x: &[Value]) -> R {
    let object = object(x)?;
    let post = on_masked(&object, field_mask::NEXT_POST, |api, this, state| {
        api.next_post_with(this, state)
    })?;
    php_out(&post)
}

fn query_the_post(x: &[Value]) -> R {
    let object = object(x)?;
    on_masked(&object, field_mask::THE_POST, |api, this, state| {
        api.the_post_with(this, state)
    })?;
    Ok(Value::Null)
}

fn query_have_posts(x: &[Value]) -> R {
    let object = object(x)?;
    let more = on_masked(&object, field_mask::HAVE_POSTS, |api, this, state| {
        api.have_posts_with(this, state)
    })?;
    Ok(Value::Bool(more))
}

fn query_rewind_posts(x: &[Value]) -> R {
    let object = object(x)?;
    on_masked(&object, field_mask::REWIND_POSTS, |api, this, state| {
        api.rewind_posts_with(this, state)
    })?;
    Ok(Value::Null)
}

fn query_next_comment(x: &[Value]) -> R {
    let object = object(x)?;
    let comment = on_masked(&object, field_mask::NEXT_COMMENT, |api, this, state| {
        api.next_comment_with(this, state)
    })?;
    php_out(&comment)
}

fn query_the_comment(x: &[Value]) -> R {
    let object = object(x)?;
    on_masked(&object, field_mask::THE_COMMENT, |api, this, state| {
        api.the_comment_with(this, state)
    })?;
    Ok(Value::Null)
}

fn query_have_comments(x: &[Value]) -> R {
    let object = object(x)?;
    let more = on_masked(&object, field_mask::HAVE_COMMENTS, |api, this, state| {
        api.have_comments_with(this, state)
    })?;
    Ok(Value::Bool(more))
}

fn query_rewind_comments(x: &[Value]) -> R {
    let object = object(x)?;
    on_masked(&object, field_mask::REWIND_COMMENTS, |api, this, state| {
        api.rewind_comments_with(this, state)
    })?;
    Ok(Value::Null)
}

fn query_setup_postdata(x: &[Value]) -> R {
    let object = object(x)?;
    let post = php_in(&a(x, 1))?;
    let set = on_masked(&object, field_mask::SETUP_POSTDATA, |api, this, state| {
        api.setup_postdata_with(this, state, &post)
    })?;
    Ok(Value::Bool(set))
}

/// `generate_postdata( $post )` (L4949): `false`, or the `compact()` array.
fn query_generate_postdata(x: &[Value]) -> R {
    let object = object(x)?;
    let post = php_in(&a(x, 1))?;
    let elements = on_masked(
        &object,
        field_mask::GENERATE_POSTDATA,
        |api, this, state| api.generate_postdata_with(this, state, &post),
    )?;
    match elements {
        Some(elements) => php_out(&elements.compact()),
        None => Ok(Value::Bool(false)),
    }
}

fn query_reset_postdata(x: &[Value]) -> R {
    let object = object(x)?;
    on_masked(&object, field_mask::RESET_POSTDATA, |api, this, state| {
        api.reset_postdata_with(this, state)
    })?;
    Ok(Value::Null)
}

/// One of the 13 conditionals that take arguments or read options, `$q` and its arguments (each `''` where left
/// out), its answer as a bool.
fn conditional(x: &[Value], name: &str, arity: usize) -> R {
    let object = object(x)?;
    let args = (1..=arity)
        .map(|i| optional(x, i, PhpValue::Str(Vec::new())))
        .collect::<Result<Vec<_>, _>>()?;
    let mask = FieldMask::conditional(name).unwrap_or(FieldMask(&[]));
    let answer = on_masked(&object, mask, |api, this, state| {
        api.conditional_with(this, state, name, &args)
    })?;
    Ok(Value::Bool(!is_empty(&answer)))
}

fn query_is_post_type_archive(x: &[Value]) -> R {
    conditional(x, "is_post_type_archive", 1)
}

fn query_is_attachment(x: &[Value]) -> R {
    conditional(x, "is_attachment", 1)
}

fn query_is_author(x: &[Value]) -> R {
    conditional(x, "is_author", 1)
}

fn query_is_category(x: &[Value]) -> R {
    conditional(x, "is_category", 1)
}

fn query_is_tag(x: &[Value]) -> R {
    conditional(x, "is_tag", 1)
}

fn query_is_tax(x: &[Value]) -> R {
    conditional(x, "is_tax", 2)
}

fn query_is_feed(x: &[Value]) -> R {
    conditional(x, "is_feed", 1)
}

fn query_is_front_page(x: &[Value]) -> R {
    conditional(x, "is_front_page", 0)
}

fn query_is_privacy_policy(x: &[Value]) -> R {
    conditional(x, "is_privacy_policy", 0)
}

fn query_is_page(x: &[Value]) -> R {
    conditional(x, "is_page", 1)
}

fn query_is_single(x: &[Value]) -> R {
    conditional(x, "is_single", 1)
}

fn query_is_singular(x: &[Value]) -> R {
    conditional(x, "is_singular", 1)
}

fn query_is_comments_popup(x: &[Value]) -> R {
    conditional(x, "is_comments_popup", 0)
}

/// `__construct( $query = '' )` (L4135): `$this->query( $query )` where the query is not empty, through `$this`
/// (a subclass's `query()` runs), the caller's own argument kept for `query()`'s assignments.
fn query_construct(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let object = object(&x)?;
    let query = optional(&x, 1, PhpValue::Str(Vec::new()))?;
    if is_empty(&query) {
        return Ok(Value::Null);
    }
    let shared = shared()?;
    let argument = Some(Argument::Passed(args.pass(1)));
    run_on(
        &shared.surface,
        &object,
        None,
        &mut PhpValue::Null,
        None,
        argument,
        |_, this, state, _| this.query(state, &query),
    )
    .map_err(thrown)?
    .settle()?;
    Ok(Value::Null)
}

/// `in_array( $name, $this->$list, true )`, PHP's `TypeError` where the list is not an array.
fn listed(name: &PhpValue, list: &Option<PhpValue>) -> Result<bool, QueryError> {
    match list {
        Some(PhpValue::Array(items)) => Ok(items.iter().any(|(_, v)| v == name)),
        other => {
            let given = other.clone().unwrap_or(PhpValue::Null);
            Err(QueryError::Type(format!(
                "in_array(): Argument #2 ($haystack) must be of type array, {} given",
                type_name(&given)
            )))
        }
    }
}

/// PHP's `get_debug_type()` of a value, as an internal function's `TypeError` names it.
fn type_name(value: &PhpValue) -> String {
    match value {
        PhpValue::Null => "null".into(),
        PhpValue::Bool(_) => "bool".into(),
        PhpValue::Int(_) => "int".into(),
        PhpValue::Float(_) => "float".into(),
        PhpValue::Str(_) => "string".into(),
        PhpValue::Array(_) => "array".into(),
        PhpValue::Object { class, .. }
        | PhpValue::Custom { class, .. }
        | PhpValue::Enum { class, .. } => String::from_utf8_lossy(class.as_ref()).into_owned(),
        _ => "mixed".into(),
    }
}

/// A compat field's value where the state maps it (`query_vars_hash`, `query_vars_changed`).
fn mapped_field<'s>(state: &'s QueryState, name: &[u8]) -> Option<&'s Option<PhpValue>> {
    match name {
        b"query_vars_hash" => Some(&state.query_vars_hash),
        b"query_vars_changed" => Some(&state.query_vars_changed),
        _ => None,
    }
}

/// `__get( $name )` (L4149): `$this->$name` where `$name` is one of `compat_fields`, else nothing (null).
fn query_magic_get(x: &[Value]) -> R {
    let object = object(x)?;
    let name = php_in(&a(x, 1))?;
    let found = on_masked(&object, field_mask::MAGIC, |_, _, state| {
        if !listed(&name, &state.compat_fields)? {
            return Ok(None);
        }
        Ok(Some(match &name {
            PhpValue::Str(bytes) => mapped_field(state, bytes).cloned(),
            _ => None,
        }))
    })?;
    match found {
        None => Ok(Value::Null),
        Some(Some(slot)) => php_out(&slot.unwrap_or(PhpValue::Null)),
        // A field the state does not map: read in `WP_Query`'s scope, as `$this->$name` reads it.
        Some(None) => helper_untouched("query_property_of", &[object, a(x, 1)]).map_err(thrown),
    }
}

/// `__isset( $name )` (L4163): `isset( $this->$name )` where `$name` is one of `compat_fields`, else `false`.
fn query_magic_isset(x: &[Value]) -> R {
    let object = object(x)?;
    let name = php_in(&a(x, 1))?;
    let found = on_masked(&object, field_mask::MAGIC, |_, _, state| {
        if !listed(&name, &state.compat_fields)? {
            return Ok(Some(false));
        }
        Ok(match &name {
            PhpValue::Str(bytes) => {
                mapped_field(state, bytes).map(|slot| !matches!(slot, None | Some(PhpValue::Null)))
            }
            _ => None,
        })
    })?;
    match found {
        Some(set) => Ok(Value::Bool(set)),
        None => {
            let pair =
                helper_untouched("query_isset_property", &[object, a(x, 1)]).map_err(thrown)?;
            let set = match &*pair.read() {
                Value::Array(items) => {
                    matches!(items.first().map(|(_, v)| v), Some(Value::Bool(true)))
                }
                _ => false,
            };
            Ok(Value::Bool(set))
        }
    }
}

/// `__call( $name, $arguments )` (L4180): `$this->$name( ...$arguments )` in `WP_Query`'s scope where `$name` is
/// one of `compat_methods` (the private `init_query_flags()` and `parse_tax_query()`), the caller's own
/// `$arguments` spread; else `false`.
fn query_magic_call(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let object = object(&x)?;
    let name = php_in(&a(&x, 1))?;
    let mask = FieldMask(&["compat_methods"]);
    let callable = on_masked(&object, mask, |_, _, state| {
        listed(&name, &state.compat_methods)
    })?;
    if !callable {
        return Ok(Value::Bool(false));
    }
    let arguments = if args.len() > 2 {
        args.pass(2)
    } else {
        Value::Array(Vec::new())
    };
    helper_untouched(
        "call",
        &[
            object,
            string(crate::query_state::QUERY_CLASS.as_bytes()),
            a(&x, 1),
            arguments,
        ],
    )
    .map_err(thrown)
}
