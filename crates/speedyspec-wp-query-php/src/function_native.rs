//! query.php's 62 functions as natives, each under its own name in [`NATIVE`](crate::NATIVE) (Proxy over
//! `$GLOBALS['wp_query']` and `$GLOBALS['wp_the_query']`).
//!
//! Each function reads the global as its `global $wp_query;` statement binds it (created, null, where it is not set,
//! as PHP's statement does), then:
//!
//! - a conditional function where `! isset( $wp_query )` raises `_doing_it_wrong()` with the translated notice
//!   (its `gettext` filters and the notice's action run through the boundary-decorated ports) and answers `false`;
//!   the loop functions answer `false` or nothing;
//! - an object of exactly `WP_Query` runs the method's body in Rust over the properties the method's mask maps
//!   ([`crate::field_mask`]); a subclass's object runs it through its `$this` (each `$this->` step called on it)
//!   for the conditionals and `generate_postdata()`, and through PHP's own dispatch for the loop functions,
//!   `setup_postdata()` and `wp_reset_postdata()`, so its override of the called method runs and its answer is
//!   returned as is;
//! - anything else goes through PHP's own dispatch (`$wp_query->is_home()`, the helper `query_method_on`, from no
//!   class's scope), as RC2 calls the method whatever the class: an object of another class answers its own method
//!   or PHP's `Error` (`Call to private method Foo::is_home() from global scope`), and a value that is no object
//!   PHP's `Error` (`Call to a member function is_home() on int`).
//!
//! `get_query_var()`, `set_query_var()`, `get_queried_object()` and `get_queried_object_id()` run the phase-2
//! natives' bodies (their full read), `query_posts()` and `wp_reset_query()` assign the global in PHP then run the
//! query and the postdata reset, and the old-slug and random-content functions run their rules over the query they
//! are given or the global they read, its whole state mapped. Every function takes its arguments unconverted, so a
//! method dispatched in PHP gets the caller's own values.
//!
//! The random-content functions that take a `WP_Query $query` raise PHP's own `TypeError` for anything else
//! (`wp_is_random_content_query(): Argument #1 ($query) must be of type WP_Query, int given`), without the
//! `called in` suffix PHP adds for a user function; `wp_random_content_pre_get_posts( $query )` is untyped and raises
//! its first callee's, `wp_is_random_content_query()`'s.
//!
//! `wp_old_slug_redirect()` and `wp_random_content_redirect()` answer whether they called `wp_redirect()`: a native
//! cannot `exit`, so the shim does (decision 3).

use speedyspec_php::native::{Args, NativeError};
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_wp_query::{GlobalQuery, QueryLoopApi, QueryThis, conditional_notice};
use speedyspec_wp_query_contracts::{QueryError, QueryState};

use crate::codec::{helper_untouched, php, string};
use crate::field_mask::{self, FieldMask};
use crate::native::{R, a, fail, shared, thrown};
use crate::query_adapters::{bytes_or_text, list};
use crate::query_native::{UntouchedNative, converted, php_in, php_out, run_on};
use crate::query_state::QUERY_CLASS;
use crate::query_this::Argument;

/// The query.php natives, by name under the namespace.
pub(crate) const NATIVES: [(&str, UntouchedNative); 62] = [
    ("get_query_var", get_query_var),
    ("get_queried_object", get_queried_object),
    ("get_queried_object_id", get_queried_object_id),
    ("set_query_var", set_query_var),
    ("query_posts", query_posts),
    ("wp_reset_query", wp_reset_query),
    ("wp_reset_postdata", wp_reset_postdata),
    ("is_archive", is_archive),
    ("is_post_type_archive", is_post_type_archive),
    ("is_attachment", is_attachment),
    ("is_author", is_author),
    ("is_category", is_category),
    ("is_tag", is_tag),
    ("is_tax", is_tax),
    ("is_date", is_date),
    ("is_day", is_day),
    ("is_feed", is_feed),
    ("is_comment_feed", is_comment_feed),
    ("is_front_page", is_front_page),
    ("is_home", is_home),
    ("is_privacy_policy", is_privacy_policy),
    ("is_month", is_month),
    ("is_page", is_page),
    ("is_paged", is_paged),
    ("is_preview", is_preview),
    ("is_robots", is_robots),
    ("is_favicon", is_favicon),
    ("is_sitemap", is_sitemap),
    ("is_random", is_random),
    ("is_search", is_search),
    ("is_single", is_single),
    ("is_singular", is_singular),
    ("is_time", is_time),
    ("is_trackback", is_trackback),
    ("is_year", is_year),
    ("is_404", is_404),
    ("is_embed", is_embed),
    ("is_main_query", is_main_query),
    ("have_posts", have_posts),
    ("in_the_loop", in_the_loop),
    ("rewind_posts", rewind_posts),
    ("the_post", the_post),
    ("have_comments", have_comments),
    ("the_comment", the_comment),
    ("setup_postdata", setup_postdata),
    ("generate_postdata", generate_postdata),
    ("wp_old_slug_redirect", wp_old_slug_redirect),
    ("_find_post_by_old_slug", find_post_by_old_slug),
    ("_find_post_by_old_date", find_post_by_old_date),
    (
        "wp_is_random_content_redirect_enabled",
        wp_is_random_content_redirect_enabled,
    ),
    ("wp_is_random_content_query", wp_is_random_content_query),
    (
        "wp_get_random_content_post_types",
        wp_get_random_content_post_types,
    ),
    (
        "wp_random_content_pre_get_posts",
        wp_random_content_pre_get_posts,
    ),
    (
        "wp_get_random_content_sample_ids",
        wp_get_random_content_sample_ids,
    ),
    (
        "_wp_random_content_sample_clause",
        wp_random_content_sample_clause,
    ),
    (
        "wp_random_content_posts_where",
        wp_random_content_posts_where,
    ),
    (
        "wp_random_content_posts_orderby",
        wp_random_content_posts_orderby,
    ),
    (
        "wp_random_content_post_limits",
        wp_random_content_post_limits,
    ),
    (
        "wp_random_content_posts_fields",
        wp_random_content_posts_fields,
    ),
    (
        "wp_random_content_posts_pre_query",
        wp_random_content_posts_pre_query,
    ),
    ("wp_random_content_redirect", wp_random_content_redirect),
    (
        "wp_random_content_flush_rewrite_rules_for_post",
        wp_random_content_flush_rewrite_rules_for_post,
    ),
];

/// What a global holds, as query.php's functions branch on it.
enum Held {
    /// Not set, or null: `! isset( $wp_query )`.
    Unset,
    /// An object, and whether its class is exactly `WP_Query`.
    Object(Value, bool),
    /// A value that is no object: a method call on it is PHP's `Error`.
    Scalar(Value),
}

/// `global $name;`: the global, created null where it is not set, as PHP's statement binds it.
fn declared(name: &str) -> Result<Held, NativeError> {
    let value =
        helper_untouched("query_declare_global", &[Value::Str(name.into())]).map_err(thrown)?;
    let shown = value.read().into_owned();
    if matches!(shown, Value::Null) {
        return Ok(Held::Unset);
    }
    if speedyspec_php::object_id(&shown).is_none() {
        return Ok(Held::Scalar(value));
    }
    let class = php("get_class", std::slice::from_ref(&value)).map_err(thrown)?;
    let exact = matches!(&*class.read(), Value::Str(s) if s == QUERY_CLASS);
    Ok(Held::Object(value, exact))
}

/// `$value->$method( ...$args )`, PHP's own dispatch with the caller's own arguments, its answer as given.
fn dispatched(value: Value, method: &str, args: Vec<Value>) -> R {
    helper_untouched(
        "query_method_on",
        &[value, Value::Str(method.into()), list(args)],
    )
    .map_err(thrown)
}

/// Whether `value` is an object that is `instanceof WP_Query`; `exact` where its class is known to be `WP_Query`.
fn is_query(value: &Value, exact: bool) -> Result<bool, NativeError> {
    if exact {
        return Ok(true);
    }
    if speedyspec_php::object_id(&value.read()).is_none() {
        return Ok(false);
    }
    let answer = helper_untouched(
        "query_instance_of",
        &[value.clone(), Value::Str(QUERY_CLASS.into())],
    )
    .map_err(thrown)?;
    Ok(matches!(answer.read().into_owned(), Value::Bool(true)))
}

/// A value's type as PHP's `TypeError` names it: its class for an object, `true` or `false` for a bool.
fn given_type(value: &Value) -> Result<String, NativeError> {
    let shown = value.read().into_owned();
    Ok(match shown {
        Value::Null => "null".into(),
        Value::Bool(true) => "true".into(),
        Value::Bool(false) => "false".into(),
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::Str(_) | Value::Bytes(_) => "string".into(),
        Value::Array(_) => "array".into(),
        _ if speedyspec_php::object_id(&shown).is_some() => {
            let class = php("get_class", std::slice::from_ref(value)).map_err(thrown)?;
            String::from_utf8_lossy(&bytes_or_text(&php_in(&class)?).map_err(fail)?).into_owned()
        }
        _ => "resource".into(),
    })
}

/// Argument `i` as the caller passed it, or `default` where it was left out.
fn passed_or(args: &Args<'_>, i: usize, default: Value) -> Value {
    if i < args.len() {
        args.pass(i)
    } else {
        default
    }
}

/// Runs `body` over `object` with its `$this`, the properties `mask` maps (all where `None`).
fn over<T>(
    object: &Value,
    mask: Option<FieldMask>,
    argument: Option<Argument>,
    body: impl FnOnce(&QueryLoopApi, &dyn QueryThis, &mut QueryState) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    let shared = shared()?;
    run_on(
        &shared.surface,
        object,
        mask,
        &mut PhpValue::Null,
        None,
        argument,
        |surface, this, state, _| body(surface, this, state),
    )
    .map_err(thrown)?
    .settle()
}

/// `get_query_var( $query_var, $default_value = '' )` (L27): `$wp_query->get( … )`.
fn get_query_var(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let raw = vec![
        passed_or(args, 0, Value::Null),
        passed_or(args, 1, Value::Str(String::new())),
    ];
    match declared("wp_query")? {
        Held::Object(object, true) => {
            let query_var = php_in(&a(&x, 0))?;
            let found = over(&object, None, None, |api, this, state| {
                api.runner()
                    .parser()
                    .get_with(this, state, &query_var, &PhpValue::Null)
            })?;
            // As `query_get()` answers: an array entry as PHP read it, the default as it was passed.
            match found {
                PhpValue::Null => Ok(raw[1].clone()),
                PhpValue::Array(_) => {
                    helper_untouched("query_var_of", &[object, raw[0].clone()]).map_err(thrown)
                }
                other => php_out(&other),
            }
        }
        Held::Object(value, false) | Held::Scalar(value) => dispatched(value, "get", raw),
        Held::Unset => dispatched(Value::Null, "get", raw),
    }
}

/// `get_queried_object()` (L41).
fn get_queried_object(_args: &Args<'_>) -> R {
    match declared("wp_query")? {
        Held::Object(object, true) => {
            let queried = over(&object, None, None, |api, this, state| {
                api.runner().parser().get_queried_object_with(this, state)
            })?;
            php_out(&queried)
        }
        Held::Object(value, false) | Held::Scalar(value) => {
            dispatched(value, "get_queried_object", Vec::new())
        }
        Held::Unset => dispatched(Value::Null, "get_queried_object", Vec::new()),
    }
}

/// `get_queried_object_id()` (L59).
fn get_queried_object_id(_args: &Args<'_>) -> R {
    match declared("wp_query")? {
        Held::Object(object, true) => {
            let id = over(&object, None, None, |api, this, state| {
                api.runner()
                    .parser()
                    .get_queried_object_id_with(this, state)
            })?;
            php_out(&id)
        }
        Held::Object(value, false) | Held::Scalar(value) => {
            dispatched(value, "get_queried_object_id", Vec::new())
        }
        Held::Unset => dispatched(Value::Null, "get_queried_object_id", Vec::new()),
    }
}

/// `set_query_var( $query_var, $value )` (L77): `$wp_query->set( … )`, the caller's own value kept for the
/// assignment.
fn set_query_var(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let raw = vec![
        passed_or(args, 0, Value::Null),
        passed_or(args, 1, Value::Null),
    ];
    match declared("wp_query")? {
        Held::Object(object, true) => {
            let query_var = php_in(&a(&x, 0))?;
            let value = php_in(&a(&x, 1))?;
            let argument = (args.len() > 1).then(|| Argument::Passed(args.pass(1)));
            over(&object, None, argument, |api, this, state| {
                api.runner()
                    .parser()
                    .set_with(this, state, &query_var, value)
            })?;
            Ok(Value::Null)
        }
        Held::Object(value, false) | Held::Scalar(value) => {
            dispatched(value, "set", raw).map(|_| Value::Null)
        }
        Held::Unset => dispatched(Value::Null, "set", raw).map(|_| Value::Null),
    }
}

/// `query_posts( $query )` (L95): `$GLOBALS['wp_query'] = new WP_Query();`, then its `query( $query )`.
fn query_posts(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let query = php_in(&a(&x, 0))?;
    let object = helper_untouched("query_new_global_query", &[]).map_err(thrown)?;
    let argument = Some(Argument::Passed(passed_or(args, 0, Value::Null)));
    let posts = over(&object, None, argument, |api, this, state| {
        api.runner().query_with(this, state, &query)
    })?;
    php_out(&posts)
}

/// `wp_reset_query()` (L109): `$GLOBALS['wp_query'] = $GLOBALS['wp_the_query'];`, then `wp_reset_postdata()`.
fn wp_reset_query(args: &Args<'_>) -> R {
    helper_untouched("query_reset_global", &[]).map_err(thrown)?;
    wp_reset_postdata(args)
}

/// `wp_reset_postdata()` (L119): `$wp_query->reset_postdata()` where it is set.
fn wp_reset_postdata(_args: &Args<'_>) -> R {
    match declared("wp_query")? {
        Held::Unset => Ok(Value::Null),
        Held::Object(object, true) => {
            over(
                &object,
                Some(field_mask::RESET_POSTDATA),
                None,
                |api, this, state| api.reset_postdata_with(this, state),
            )?;
            Ok(Value::Null)
        }
        Held::Object(value, false) | Held::Scalar(value) => {
            dispatched(value, "reset_postdata", Vec::new()).map(|_| Value::Null)
        }
    }
}

/// The version each conditional function's unset-global notice names.
fn notice_version(name: &str) -> &'static str {
    match name {
        "is_sitemap" => "7.1.0",
        "is_random" => "7.2.0",
        "is_main_query" => "6.1.0",
        _ => "3.1.0",
    }
}

/// A conditional function (L161-L947): the unset-global notice and `false`, else `$wp_query->{$name}( ...$args )`,
/// its `arity` arguments each `''` where left out.
fn conditional(args: &Args<'_>, name: &str, arity: usize) -> R {
    let x = converted(args, arity)?;
    let held = declared("wp_query")?;
    let shared = shared()?;
    if matches!(held, Held::Unset) {
        conditional_notice(shared.runner.as_ref(), name, notice_version(name)).map_err(fail)?;
        return Ok(Value::Bool(false));
    }
    if name == "is_main_query" {
        main_query_notice(&shared)?;
    }
    let raw: Vec<Value> = (0..arity)
        .map(|i| passed_or(args, i, Value::Str(String::new())))
        .collect();
    match held {
        Held::Object(object, exact) if is_query(&object, exact)? => {
            let given = (0..arity)
                .map(|i| match x.get(i) {
                    Some(value) => php_in(value),
                    None => Ok(PhpValue::Str(Vec::new())),
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mask = FieldMask::conditional(name).unwrap_or(FieldMask(&[]));
            let answer = over(&object, Some(mask), None, |_, this, state| {
                this.conditional(state, name, &given)
            })?;
            php_out(&answer)
        }
        Held::Object(value, _) | Held::Scalar(value) => dispatched(value, name, raw),
        Held::Unset => Ok(Value::Bool(false)),
    }
}

/// `is_main_query()`'s notice inside `pre_get_posts` (L932-L944): `_doing_it_wrong( __FUNCTION__, sprintf( __( 'In
/// %1$s, use the %2$s method, not the %3$s function. See %4$s.' ), …, __( '…/is_main_query/' ) ), '3.7.0' )`.
fn main_query_notice(shared: &crate::Shared) -> Result<(), NativeError> {
    let ports = shared.runner.ports();
    let current = ports.registry_hooks.query_current_filter();
    if current != PhpValue::Str(b"pre_get_posts".to_vec()) {
        return Ok(());
    }
    let port_failed =
        |e: speedyspec_wp_i18n_contracts::PortError| fail(QueryError::Hook(e.to_string()));
    let format = ports
        .l10n
        .translate("In %1$s, use the %2$s method, not the %3$s function. See %4$s.")
        .map_err(port_failed)?;
    let url = ports
        .l10n
        .translate("https://developer.wordpress.org/reference/functions/is_main_query/")
        .map_err(port_failed)?;
    let message = php(
        "sprintf",
        &[
            format,
            Value::Str("<code>pre_get_posts</code>".into()),
            Value::Str("<code>WP_Query->is_main_query()</code>".into()),
            Value::Str("<code>is_main_query()</code>".into()),
            url,
        ],
    )
    .map_err(thrown)?;
    let message = bytes_or_text(&php_in(&message)?).map_err(fail)?;
    ports
        .notices
        .doing_it_wrong("is_main_query", &message, "3.7.0");
    Ok(())
}

macro_rules! conditionals {
    ($($function:ident: $arity:expr),* $(,)?) => {
        $(
            fn $function(args: &Args<'_>) -> R {
                conditional(args, stringify!($function), $arity)
            }
        )*
    };
}

conditionals! {
    is_archive: 0,
    is_post_type_archive: 1,
    is_attachment: 1,
    is_author: 1,
    is_category: 1,
    is_tag: 1,
    is_tax: 2,
    is_date: 0,
    is_day: 0,
    is_feed: 1,
    is_comment_feed: 0,
    is_front_page: 0,
    is_home: 0,
    is_privacy_policy: 0,
    is_month: 0,
    is_page: 1,
    is_paged: 0,
    is_preview: 0,
    is_robots: 0,
    is_favicon: 0,
    is_sitemap: 0,
    is_random: 0,
    is_search: 0,
    is_single: 1,
    is_singular: 1,
    is_time: 0,
    is_trackback: 0,
    is_year: 0,
    is_404: 0,
    is_embed: 0,
    is_main_query: 0,
}

/// A loop function (L988-L1087): `unset` where `! isset( $wp_query )`, else `$wp_query->$method()`: an exact
/// `WP_Query`'s body over its mask, and PHP's dispatch for any other value (a subclass's override runs).
fn looped(
    method: &str,
    mask: FieldMask,
    unset: Value,
    body: fn(&QueryLoopApi, &dyn QueryThis, &mut QueryState) -> Result<PhpValue, QueryError>,
) -> R {
    match declared("wp_query")? {
        Held::Unset => Ok(unset),
        Held::Object(object, true) => {
            let answer = over(&object, Some(mask), None, body)?;
            php_out(&answer)
        }
        Held::Object(value, false) | Held::Scalar(value) => dispatched(value, method, Vec::new()),
    }
}

fn have_posts(_args: &Args<'_>) -> R {
    looped(
        "have_posts",
        field_mask::HAVE_POSTS,
        Value::Bool(false),
        |api, this, state| api.have_posts_with(this, state).map(PhpValue::Bool),
    )
}

/// `in_the_loop()` (L1016): `$wp_query->in_the_loop`, read from outside the object.
fn in_the_loop(_args: &Args<'_>) -> R {
    match declared("wp_query")? {
        Held::Unset => Ok(Value::Bool(false)),
        Held::Object(value, _) | Held::Scalar(value) => helper_untouched(
            "query_public_property",
            &[value, Value::Str("in_the_loop".into())],
        )
        .map_err(thrown),
    }
}

fn rewind_posts(_args: &Args<'_>) -> R {
    looped(
        "rewind_posts",
        field_mask::REWIND_POSTS,
        Value::Null,
        |api, this, state| api.rewind_posts_with(this, state).map(|()| PhpValue::Null),
    )
}

fn the_post(_args: &Args<'_>) -> R {
    looped(
        "the_post",
        field_mask::THE_POST,
        Value::Null,
        |api, this, state| api.the_post_with(this, state).map(|()| PhpValue::Null),
    )
}

fn have_comments(_args: &Args<'_>) -> R {
    looped(
        "have_comments",
        field_mask::HAVE_COMMENTS,
        Value::Bool(false),
        |api, this, state| api.have_comments_with(this, state).map(PhpValue::Bool),
    )
}

fn the_comment(_args: &Args<'_>) -> R {
    looped(
        "the_comment",
        field_mask::THE_COMMENT,
        Value::Null,
        |api, this, state| api.the_comment_with(this, state).map(|()| PhpValue::Null),
    )
}

/// `setup_postdata()` and `generate_postdata()` (L1945, L1965): `$wp_query->$method( $post )` where `$wp_query` is a
/// `WP_Query`, else `false`. A subclass's `setup_postdata()` is PHP's dispatch, its answer returned as is.
fn postdata(args: &Args<'_>, generate: bool) -> R {
    let x = converted(args, 1)?;
    let Held::Object(object, exact) = declared("wp_query")? else {
        return Ok(Value::Bool(false));
    };
    if !is_query(&object, exact)? {
        return Ok(Value::Bool(false));
    }
    if !generate && !exact {
        return dispatched(
            object,
            "setup_postdata",
            vec![passed_or(args, 0, Value::Null)],
        );
    }
    let post = php_in(&a(&x, 0))?;
    if generate {
        let elements = over(
            &object,
            Some(field_mask::GENERATE_POSTDATA),
            None,
            |_, this, state| this.generate_postdata(state, &post),
        )?;
        return php_out(&elements);
    }
    let set = over(
        &object,
        Some(field_mask::SETUP_POSTDATA),
        None,
        |_, this, state| this.setup_postdata(state, &post),
    )?;
    Ok(Value::Bool(set))
}

fn setup_postdata(args: &Args<'_>) -> R {
    postdata(args, false)
}

fn generate_postdata(args: &Args<'_>) -> R {
    postdata(args, true)
}

/// A function over `$wp_query` as [`GlobalQuery`] holds it (`None` where it is not set), its whole state mapped;
/// PHP's `Error` for a value that is no object, at the first method RC2 calls on it.
fn over_global<T>(
    first_method: &str,
    body: impl FnOnce(GlobalQuery<'_>) -> Result<T, QueryError>,
) -> Result<T, NativeError> {
    match declared("wp_query")? {
        Held::Unset => body(None).map_err(fail),
        Held::Object(object, _) => over(&object, None, None, |_, this, state| {
            body(Some((this, state)))
        }),
        Held::Scalar(value) => {
            dispatched(value, first_method, Vec::new())?;
            Err(NativeError::Silent)
        }
    }
}

fn wp_old_slug_redirect(_args: &Args<'_>) -> R {
    let redirect = shared()?.redirect.clone();
    let redirected = over_global("is_404", |global| redirect.old_slug_redirect(global))?;
    Ok(Value::Bool(redirected))
}

fn find_post_by_old_slug(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let post_type = php_in(&a(&x, 0))?;
    let redirect = shared()?.redirect.clone();
    let id = over_global("get", |global| {
        redirect.find_post_by_old_slug(global, &post_type)
    })?;
    Ok(Value::Int(id))
}

fn find_post_by_old_date(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let post_type = php_in(&a(&x, 0))?;
    let redirect = shared()?.redirect.clone();
    let id = over_global("get", |global| {
        redirect.find_post_by_old_date(global, &post_type)
    })?;
    Ok(Value::Int(id))
}

fn wp_is_random_content_redirect_enabled(_args: &Args<'_>) -> R {
    let enabled = shared()?.random.redirect_enabled().map_err(fail)?;
    Ok(Value::Bool(enabled))
}

/// The query a random-content function is given as its `i`th argument (from 0), checked as `function`'s typed
/// parameter `WP_Query $query` checks it: PHP's own `TypeError` for anything that is not `instanceof WP_Query`.
fn query_arg(x: &[Value], i: usize, function: &str) -> Result<Value, NativeError> {
    let value = a(x, i);
    if is_query(&value, false)? {
        return Ok(value);
    }
    Err(NativeError::throw(
        "TypeError",
        format!(
            "{function}(): Argument #{} ($query) must be of type WP_Query, {} given",
            i + 1,
            given_type(&value)?
        ),
    ))
}

fn wp_is_random_content_query(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let query = query_arg(&x, 0, "wp_is_random_content_query")?;
    let random = shared()?.random.clone();
    let answer = over(&query, None, None, |_, this, state| {
        random.is_random_content_query(this, state)
    })?;
    Ok(Value::Bool(answer))
}

fn wp_get_random_content_post_types(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let query = query_arg(&x, 0, "wp_get_random_content_post_types")?;
    let random = shared()?.random.clone();
    let types = over(&query, None, None, |_, this, state| {
        random.post_types(this, state)
    })?;
    php_out(&PhpValue::Array(
        types
            .into_iter()
            .enumerate()
            .map(|(i, v)| (speedyspec_php_serialize::PhpKey::Int(i as i64), v))
            .collect(),
    ))
}

/// `wp_random_content_pre_get_posts( $query )` (L1413): untyped, so a value that is no `WP_Query` meets its first
/// callee's typed parameter, `wp_is_random_content_query( WP_Query $query )`.
fn wp_random_content_pre_get_posts(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let query = query_arg(&x, 0, "wp_is_random_content_query")?;
    let random = shared()?.random.clone();
    over(&query, None, None, |_, this, state| {
        random.pre_get_posts(this, state)
    })?;
    Ok(Value::Null)
}

fn wp_get_random_content_sample_ids(_args: &Args<'_>) -> R {
    let ids = shared()?.random.sample_ids().map_err(fail)?;
    Ok(list(ids.into_iter().map(Value::Int).collect()))
}

fn wp_random_content_sample_clause(args: &Args<'_>) -> R {
    let x = converted(args, 1)?;
    let ids = php_in(&a(&x, 0))?;
    let clause = shared()?.random.sample_clause(&ids).map_err(fail)?;
    Ok(string(&clause))
}

/// A random-content clause filter's body over the query's `$this`.
type ClauseFilter = fn(
    &speedyspec_wp_query::RandomContentApi,
    &PhpValue,
    &dyn QueryThis,
    &mut QueryState,
) -> Result<Vec<u8>, QueryError>;

/// One of the four clause filters, `function( $value, WP_Query $query )`: its string answer.
fn clause_filter(args: &Args<'_>, function: &str, body: ClauseFilter) -> R {
    let x = converted(args, 2)?;
    let query = query_arg(&x, 1, function)?;
    let value = php_in(&a(&x, 0))?;
    let random = shared()?.random.clone();
    let clause = over(&query, None, None, |_, this, state| {
        body(&random, &value, this, state)
    })?;
    Ok(string(&clause))
}

fn wp_random_content_posts_where(args: &Args<'_>) -> R {
    clause_filter(
        args,
        "wp_random_content_posts_where",
        |api, value, this, state| api.posts_where(value, this, state),
    )
}

fn wp_random_content_posts_orderby(args: &Args<'_>) -> R {
    clause_filter(
        args,
        "wp_random_content_posts_orderby",
        |api, value, this, state| api.posts_orderby(value, this, state),
    )
}

fn wp_random_content_post_limits(args: &Args<'_>) -> R {
    clause_filter(
        args,
        "wp_random_content_post_limits",
        |api, value, this, state| api.post_limits(value, this, state),
    )
}

fn wp_random_content_posts_fields(args: &Args<'_>) -> R {
    clause_filter(
        args,
        "wp_random_content_posts_fields",
        |api, value, this, state| api.posts_fields(value, this, state),
    )
}

fn wp_random_content_posts_pre_query(args: &Args<'_>) -> R {
    let x = converted(args, 2)?;
    let query = query_arg(&x, 1, "wp_random_content_posts_pre_query")?;
    let posts = php_in(&a(&x, 0))?;
    let random = shared()?.random.clone();
    let answer = over(&query, None, None, |_, this, state| {
        random.posts_pre_query(posts, this, state)
    })?;
    php_out(&answer)
}

/// `wp_random_content_redirect()` (L1823) over `$wp_the_query`, where it is a `WP_Query`.
fn wp_random_content_redirect(_args: &Args<'_>) -> R {
    let random = shared()?.random.clone();
    let held = match declared("wp_the_query")? {
        Held::Object(object, exact) => is_query(&object, exact)?.then_some(object),
        _ => None,
    };
    let redirected = match held {
        Some(object) => over(&object, None, None, |_, this, state| {
            random.redirect(Some((this, state)))
        })?,
        None => random.redirect(None).map_err(fail)?,
    };
    Ok(Value::Bool(redirected))
}

fn wp_random_content_flush_rewrite_rules_for_post(args: &Args<'_>) -> R {
    let x = converted(args, 4)?;
    let given = |i: usize, default: PhpValue| match x.get(i) {
        Some(value) => php_in(value),
        None => Ok(default),
    };
    let post_id = given(0, PhpValue::Null)?;
    let post = given(1, PhpValue::Null)?;
    let update = given(2, PhpValue::Bool(false))?;
    let post_before = given(3, PhpValue::Null)?;
    shared()?
        .random
        .flush_rewrite_rules_for_post(&post_id, &post, &update, &post_before)
        .map_err(fail)?;
    Ok(Value::Null)
}
