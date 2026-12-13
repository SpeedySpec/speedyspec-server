//! `rewrite.php`'s global functions as native functions. Each acts on the `$wp_rewrite` global through PHP's own method
//! dispatch, so a plugin's `WP_Rewrite` subclass overrides run and property writes land on the live object. Nothing
//! is cached between calls.
//!
//! The runtime strips WordPress's own declarations of these names as the files compile, because natives are in the
//! name snapshot it takes (`BootOptions::strip_native_under` in `speedyspec-php`).

use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::{Key, Value};
use std::rc::Rc;

use speedyspec_cqrs::QueryRef;
use speedyspec_wp_rewrite::{RewriteError, UrlToPostId};

use crate::PhpRewriteObject;
use crate::adapters::query_vars_of;
use crate::native::shared;
use crate::values::{arg, text, truthy};

/// A rewrite failure: a PHP exception it carries is rethrown unchanged, as it would have left WordPress's function;
/// anything else is a `RuntimeException`.
fn rewrite_error(err: RewriteError) -> NativeError {
    match err
        .cause
        .as_ref()
        .and_then(|cause| cause.downcast_ref::<Value>())
    {
        Some(exception) => NativeError::Rethrow(exception.clone()),
        None => fail(err.message),
    }
}

fn fail(err: impl std::fmt::Display) -> NativeError {
    NativeError::throw("RuntimeException", err.to_string())
}

/// A PHP call; an exception it throws is rethrown unchanged, as it would have propagated through WordPress's function.
fn php_call(callable: &Value, args: &[Value]) -> Result<Value, NativeError> {
    speedyspec_php::call_catching(callable, args).map_err(|failure| match failure.exception {
        Some(exception) => NativeError::Rethrow(exception),
        None => fail(format!("{:?}", failure.error)),
    })
}

/// The `$wp_rewrite` global as it is now, `null` when there is none.
fn wp_rewrite() -> Result<Value, NativeError> {
    speedyspec_php::eval(
        "speedyspec://wp-rewrite-global",
        "return $GLOBALS['wp_rewrite'] ?? null;",
    )
    .map_err(fail)
}

/// `$wp_rewrite->$method( ...$args )`, dispatched by PHP.
fn call_on(object: &Value, method: &str, args: &[Value]) -> Result<Value, NativeError> {
    if matches!(object, Value::Null) {
        return Err(NativeError::throw(
            "Error",
            format!("Call to a member function {method}() on null"),
        ));
    }
    let callable = Value::Array(vec![
        (Key::Int(0), object.clone()),
        (Key::Int(1), Value::Str(method.into())),
    ]);
    php_call(&callable, args)
}

fn rewrite_call(method: &str, args: &[Value]) -> Result<Value, NativeError> {
    call_on(&wp_rewrite()?, method, args)
}

/// The first `count` arguments as given: a method's own defaults fill the rest.
fn given(args: &[Value], count: usize) -> &[Value] {
    &args[..args.len().min(count)]
}

fn add_rewrite_rule(args: &[Value]) -> Result<Value, NativeError> {
    rewrite_call("add_rule", given(args, 3))?;
    Ok(Value::Null)
}

fn add_rewrite_tag(args: &[Value]) -> Result<Value, NativeError> {
    let tag = arg(args, 0).map(text).unwrap_or_default();
    let bytes = tag.as_bytes();
    if bytes.len() < 3 || bytes[0] != b'%' || bytes[bytes.len() - 1] != b'%' {
        return Ok(Value::Null);
    }
    let regex = arg(args, 1).cloned().unwrap_or(Value::Null);
    let mut query = arg(args, 2).cloned().unwrap_or(Value::Str(String::new()));
    if !truthy(&query) {
        let query_var = tag.trim_matches('%').to_string();
        // `$wp->add_query_var( $qv )`, dispatched by PHP: a missing `$wp` is WordPress's `Error`, and an override's
        // exception propagates unchanged.
        let wp = speedyspec_php::eval("speedyspec://wp-global", "return $GLOBALS['wp'] ?? null;")
            .map_err(fail)?;
        call_on(&wp, "add_query_var", &[Value::Str(query_var.clone())])?;
        query = Value::Str(format!("{query_var}="));
    }
    rewrite_call("add_rewrite_tag", &[Value::Str(tag), regex, query])?;
    Ok(Value::Null)
}

fn remove_rewrite_tag(args: &[Value]) -> Result<Value, NativeError> {
    rewrite_call("remove_rewrite_tag", given(args, 1))?;
    Ok(Value::Null)
}

/// `add_permastruct()`: a non-array `$args` is `with_front`; a fourth argument (WordPress's `func_num_args() === 4`)
/// is the legacy `ep_mask`.
fn add_permastruct(args: &[Value]) -> Result<Value, NativeError> {
    let mut entries = match arg(args, 2) {
        None => Vec::new(),
        Some(Value::Array(entries)) => entries.clone(),
        Some(other) => vec![(Key::Str("with_front".into()), other.clone())],
    };
    if args.len() == 4 {
        let mask = args[3].clone();
        match entries
            .iter_mut()
            .find(|(key, _)| matches!(key, Key::Str(name) if name == "ep_mask"))
        {
            Some(entry) => entry.1 = mask,
            None => entries.push((Key::Str("ep_mask".into()), mask)),
        }
    }
    rewrite_call(
        "add_permastruct",
        &[
            arg(args, 0).cloned().unwrap_or(Value::Null),
            arg(args, 1).cloned().unwrap_or(Value::Null),
            Value::Array(entries),
        ],
    )?;
    Ok(Value::Null)
}

fn remove_permastruct(args: &[Value]) -> Result<Value, NativeError> {
    rewrite_call("remove_permastruct", given(args, 1))?;
    Ok(Value::Null)
}

/// `add_feed()`: the feed joins `$wp_rewrite->feeds` (strict check), and `$callback` replaces whatever the hook held.
fn add_feed(args: &[Value]) -> Result<Value, NativeError> {
    let name = arg(args, 0).cloned().unwrap_or(Value::Null);
    let callback = arg(args, 1).cloned().unwrap_or(Value::Null);
    let rewrite = wp_rewrite()?;
    if matches!(rewrite, Value::Null) {
        return Err(NativeError::throw(
            "Error",
            "Attempt to read property \"feeds\" on null",
        ));
    }
    let append = speedyspec_php::eval(
        "speedyspec://wp-rewrite-add-feed",
        "return static function ($rewrite, $feedname) { if (! in_array($feedname, $rewrite->feeds, true)) { $rewrite->feeds[] = $feedname; } };",
    )
    .map_err(fail)?;
    php_call(&append, &[rewrite, name.clone()])?;
    let hook = Value::Str(format!("do_feed_{}", text(&name)));
    php_call(
        &Value::Str("remove_action".into()),
        &[hook.clone(), hook.clone()],
    )?;
    php_call(
        &Value::Str("add_action".into()),
        &[hook.clone(), callback, Value::Int(10), Value::Int(2)],
    )?;
    Ok(hook)
}

fn flush_rewrite_rules(args: &[Value]) -> Result<Value, NativeError> {
    let rewrite = wp_rewrite()?;
    let flush = Value::Array(vec![
        (Key::Int(0), rewrite.clone()),
        (Key::Int(1), Value::Str("flush_rules".into())),
    ]);
    if truthy(&php_call(&Value::Str("is_callable".into()), &[flush])?) {
        let hard = arg(args, 0).cloned().unwrap_or(Value::Bool(true));
        call_on(&rewrite, "flush_rules", &[hard])?;
    }
    Ok(Value::Null)
}

fn add_rewrite_endpoint(args: &[Value]) -> Result<Value, NativeError> {
    let query_var = arg(args, 2).cloned().unwrap_or(Value::Bool(true));
    rewrite_call(
        "add_endpoint",
        &[
            arg(args, 0).cloned().unwrap_or(Value::Null),
            arg(args, 1).cloned().unwrap_or(Value::Null),
            query_var,
        ],
    )?;
    Ok(Value::Null)
}

/// Clears the stored rules so they regenerate in the new language.
fn wp_flush_rewrite_rules_on_site_language_change(_: &[Value]) -> Result<Value, NativeError> {
    shared()?
        .service
        .deps()
        .options
        .update("rewrite_rules", "")
        .map_err(|err: RewriteError| fail(err.message))?;
    Ok(Value::Null)
}

/// `_wp_filter_taxonomy_base()`: a non-empty base loses a leading `/index.php/` and its outer slashes.
fn wp_filter_taxonomy_base(args: &[Value]) -> Result<Value, NativeError> {
    let base = arg(args, 0).cloned().unwrap_or(Value::Null);
    if !truthy(&base) {
        return Ok(base);
    }
    let base = text(&base);
    let base = base.strip_prefix("/index.php/").unwrap_or(&base);
    Ok(Value::Str(base.trim_matches('/').to_string()))
}

/// `url_to_postid( $url )`, through the bus (`UrlToPostId`), reading the `$wp_rewrite` global through PHP's dispatch
/// only where WordPress reads it.
fn url_to_postid(args: &[Value]) -> Result<Value, NativeError> {
    let shared = shared()?;
    let object = Rc::new(PhpRewriteObject);
    let url = arg(args, 0).map(text).unwrap_or_default();
    let id = QueryRef::new(shared.container.clone())
        .call(UrlToPostId { object, url })
        .map_err(fail)?
        .map_err(rewrite_error)?;
    Ok(Value::Int(i64::try_from(id).unwrap_or(i64::MAX)))
}

/// `wp_resolve_numeric_slug_conflicts( $query_vars = array() )`: the change is computed in Rust (`numeric_slug_resolution`)
/// and applied to the array as given, so every other entry keeps its value and type, as in WordPress. A value that is
/// not an array has no `year`, `monthnum` or `day` offset set, and comes back unchanged.
fn wp_resolve_numeric_slug_conflicts(args: &[Value]) -> Result<Value, NativeError> {
    let given = arg(args, 0).cloned().unwrap_or(Value::Array(Vec::new()));
    let Value::Array(mut entries) = given else {
        return Ok(given);
    };
    let vars = query_vars_of(&Value::Array(entries.clone()));
    let Some(resolution) = shared()?
        .service
        .numeric_slug_resolution(&vars)
        .map_err(rewrite_error)?
    else {
        return Ok(Value::Array(entries));
    };
    let set = |entries: &mut Vec<(Key, Value)>, name: &str, value: Value| {
        match entries
            .iter_mut()
            .find(|(key, _)| matches!(key, Key::Str(k) if k == name))
        {
            Some(entry) => entry.1 = value,
            None => entries.push((Key::Str(name.into()), value)),
        }
    };
    set(&mut entries, "page", Value::Int(resolution.page));
    entries.retain(|(key, _)| !matches!(key, Key::Str(k) if matches!(k.as_str(), "year" | "monthnum" | "day")));
    set(&mut entries, "name", Value::Str(resolution.name));
    Ok(Value::Array(entries))
}

pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    vec![
        native::function("add_rewrite_rule", add_rewrite_rule),
        native::function("add_rewrite_tag", add_rewrite_tag),
        native::function("remove_rewrite_tag", remove_rewrite_tag),
        native::function("add_permastruct", add_permastruct),
        native::function("remove_permastruct", remove_permastruct),
        native::function("add_feed", add_feed),
        native::function("flush_rewrite_rules", flush_rewrite_rules),
        native::function("add_rewrite_endpoint", add_rewrite_endpoint),
        native::function(
            "wp_flush_rewrite_rules_on_site_language_change",
            wp_flush_rewrite_rules_on_site_language_change,
        ),
        native::function("_wp_filter_taxonomy_base", wp_filter_taxonomy_base),
        native::function("url_to_postid", url_to_postid),
        native::function(
            "wp_resolve_numeric_slug_conflicts",
            wp_resolve_numeric_slug_conflicts,
        ),
    ]
}
