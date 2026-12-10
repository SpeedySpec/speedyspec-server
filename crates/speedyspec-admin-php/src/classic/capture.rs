//! Running a classic screen's hooks and keeping what they print: a hook run whole ([`buffered`], for `do_action()`
//! and a page's hook) and each callback of an action on its own ([`capture_action`], `_wp_admin_capture_action()`).
//!
//! Every run opens its own output buffer and closes whatever the callbacks left open above it, so the caller's
//! buffers stay as they were. A `wp_die()`, a `wp_redirect()` or an `exit` ends the run as [`Interrupted`].

use speedyspec_admin_contracts::{CapturedOutput, Interrupted};
use speedyspec_hooks::{Key, Value};
use speedyspec_php::{CallFailure, PhpError};

use super::die::Interception;
use crate::php_array::{get, list};
use crate::wp::{object_vars, php_bytes, php_int, prop, truthy};

/// `$name( ...$args )`, the failure kept.
pub(crate) fn php(name: &str, args: &[Value]) -> Result<Value, CallFailure> {
    speedyspec_php::call_catching(&Value::Str(name.to_owned()), args)
}

/// `$object->$name( ...$args )`.
pub(crate) fn method(object: &Value, name: &str, args: &[Value]) -> Result<Value, CallFailure> {
    speedyspec_php::call_catching(
        &Value::Array(vec![
            (Key::Int(0), object.clone()),
            (Key::Int(1), Value::Str(name.to_owned())),
        ]),
        args,
    )
}

/// `ob_get_level()`, `None` when PHP cannot be called.
pub(crate) fn ob_level() -> Option<i64> {
    php("ob_get_level", &[]).ok().map(|v| php_int(&v))
}

/// Whether an `exit` (or a fatal error) is on its way out of the script: PHP refuses to run until it has unwound.
/// An `exit` from a top-level call returns to the caller and leaves PHP usable; one below a native function does not.
pub(crate) fn exit_pending() -> bool {
    ob_level().is_none()
}

/// Closes every output buffer above `level`, discarding what they hold.
pub(crate) fn unwind_to(level: i64) {
    while ob_level().is_some_and(|now| now > level) {
        if php("ob_end_clean", &[]).is_err() {
            break;
        }
    }
}

/// `defined( 'WP_DEBUG' ) && WP_DEBUG`.
fn debugging() -> bool {
    php("defined", &[Value::Str("WP_DEBUG".into())]).is_ok_and(|v| truthy(&v))
        && php("constant", &[Value::Str("WP_DEBUG".into())]).is_ok_and(|v| truthy(&v))
}

/// Logs `{label} failed: {message}` when `WP_DEBUG` is on (the text never reaches a response).
pub(crate) fn log_failure(label: &[u8], failure: &CallFailure) {
    if !debugging() {
        return;
    }
    let message = match &failure.exception {
        Some(exception) => method(exception, "getMessage", &[])
            .map(|m| php_bytes(&m))
            .unwrap_or_default(),
        None => failure.error.to_string().into_bytes(),
    };
    let mut line = label.to_vec();
    line.extend_from_slice(b" failed: ");
    line.extend_from_slice(&message);
    let _ = php("error_log", &[crate::wp::php_string(line)]);
}

/// Why a run failed: the die or redirect the interception saw, an `exit`, else a die with no message (an uncaught
/// exception; its text is only logged).
fn interrupted(interception: &Interception, failure: &CallFailure) -> Interrupted {
    if let Some(seen) = interception.take() {
        return seen;
    }
    match failure.error {
        PhpError::Exit(_) => Interrupted::Exited,
        _ => Interrupted::Died {
            message: String::new(),
            status: 500,
        },
    }
}

/// Runs `run` inside its own output buffer with `wp_die()` and `wp_redirect()` intercepted; what it printed, or why
/// it did not return. Buffers it left open are closed: on success what they hold is kept (as PHP flushes them at the
/// end of a script), on failure discarded.
pub(crate) fn buffered(
    label: &[u8],
    run: impl FnOnce() -> Result<Value, CallFailure>,
) -> Result<String, Interrupted> {
    let Ok(interception) = Interception::begin(true) else {
        // Unintercepted, a die or redirect would end the request: the run does not start.
        return Err(Interrupted::Died {
            message: String::new(),
            status: 500,
        });
    };
    let Some(level) = ob_level() else {
        return Err(Interrupted::Died {
            message: String::new(),
            status: 500,
        });
    };
    if php("ob_start", &[]).is_err() {
        return Err(Interrupted::Died {
            message: String::new(),
            status: 500,
        });
    }
    let result = run();
    match result {
        Ok(_) => Ok(collect(level)),
        Err(failure) => {
            unwind_to(level);
            log_failure(label, &failure);
            Err(interrupted(&interception, &failure))
        }
    }
}

/// What the buffer opened above `level` holds, with whatever the run left open above it flushed into it first; the
/// buffer is closed.
fn collect(level: i64) -> String {
    while ob_level().is_some_and(|now| now > level + 1) {
        if php("ob_end_flush", &[]).is_err() {
            break;
        }
    }
    if !ob_level().is_some_and(|now| now > level) {
        // The run closed this buffer itself.
        return String::new();
    }
    let html = php("ob_get_clean", &[])
        .map(|v| php_bytes(&v))
        .unwrap_or_default();
    unwind_to(level);
    String::from_utf8_lossy(&html).into_owned()
}

/// `wp_admin_capture_callback()`: one callback's output, or an error (its buffers closed) when it threw, died,
/// redirected or exited; and whether the exit is ending the script.
fn capture_callback(callback: &Value, args: &[Value], label: &[u8]) -> Captured {
    match buffered(label, || speedyspec_php::call_catching(callback, args)) {
        Ok(html) => Captured {
            output: CapturedOutput { html, error: false },
            why: None,
            ending: false,
        },
        Err(why) => Captured {
            output: CapturedOutput {
                html: String::new(),
                error: true,
            },
            ending: why == Interrupted::Exited && exit_pending(),
            why: Some(why),
        },
    }
}

/// One callback's capture: its output, why it did not return, and whether its `exit` is ending the script.
struct Captured {
    output: CapturedOutput,
    why: Option<Interrupted>,
    ending: bool,
}

/// What [`capture_action`] captured: each callback's output in order, why the action stopped (when it stops at a
/// callback's die, redirect or exit), and whether an `exit` is ending the script.
pub(crate) struct ActionCapture {
    pub(crate) outputs: Vec<CapturedOutput>,
    pub(crate) stopped: Option<Interrupted>,
    pub(crate) ending: bool,
}

/// `_wp_admin_callback_name()`: `function`, `Class::method` or `closure`, for the log.
pub(crate) fn callback_name(callback: &Value) -> Vec<u8> {
    match &*callback.read() {
        Value::Str(_) | Value::Bytes(_) => php_bytes(callback),
        Value::Array(parts) if parts.len() == 2 => {
            let class = match get(parts, &Key::Int(0)) {
                Some(object @ Value::Opaque(_)) => php("get_class", std::slice::from_ref(object))
                    .map(|v| php_bytes(&v))
                    .unwrap_or_default(),
                Some(other) => php_bytes(other),
                None => Vec::new(),
            };
            let name = get(parts, &Key::Int(1)).map(php_bytes).unwrap_or_default();
            [class, b"::".to_vec(), name].concat()
        }
        _ => b"closure".to_vec(),
    }
}

/// The hook global `$GLOBALS[$global][$name]` (an array entry, or an `ArrayAccess` proxy's), if set.
pub(crate) fn hook_global_entry(global: &str, name: &str) -> Option<Value> {
    let key = Value::Str(name.to_owned());
    match speedyspec_php::global(global)? {
        Value::Array(entries) => get(&entries, &Key::Str(name.to_owned())).cloned(),
        proxy @ Value::Opaque(_) => {
            let exists = method(&proxy, "offsetExists", std::slice::from_ref(&key)).ok()?;
            if !truthy(&exists) {
                return None;
            }
            method(&proxy, "offsetGet", &[key]).ok()
        }
        _ => None,
    }
}

/// `++$wp_actions[ $hook_name ]` (1 when it was not set).
fn count_action(name: &str) {
    let key = Key::Str(name.to_owned());
    match speedyspec_php::global("wp_actions") {
        Some(Value::Array(mut entries)) => {
            let next = get(&entries, &key).map_or(0, php_int) + 1;
            crate::php_array::set(&mut entries, key, Value::Int(next));
            let _ = speedyspec_php::set_global("wp_actions", &Value::Array(entries));
        }
        Some(proxy @ Value::Opaque(_)) => {
            let now = hook_global_entry("wp_actions", name).map_or(0, |v| php_int(&v));
            let _ = method(
                &proxy,
                "offsetSet",
                &[Value::Str(name.to_owned()), Value::Int(now + 1)],
            );
        }
        _ => {}
    }
}

/// A hook's callbacks by priority, as `WP_Hook::$callbacks` holds them now.
pub(crate) fn hook_callbacks(name: &str) -> Vec<(Key, Value)> {
    let Some(hook) = hook_global_entry("wp_filter", name) else {
        return Vec::new();
    };
    let declared = object_vars(&hook)
        .ok()
        .map(|vars| prop(&vars, "callbacks"))
        .filter(|v| matches!(v, Value::Array(_)));
    let callbacks = match declared {
        Some(callbacks) => callbacks,
        // SpeedySpec's `WP_Hook` keeps them in the Rust store, behind `__get()`.
        None => method(&hook, "__get", &[Value::Str("callbacks".into())]).unwrap_or(Value::Null),
    };
    match callbacks.read().into_owned() {
        Value::Array(by_priority) => by_priority,
        _ => Vec::new(),
    }
}

pub(crate) fn priority_number(key: &Key) -> f64 {
    match key {
        Key::Int(i) => *i as f64,
        Key::Str(s) => crate::wp::numeric(&Value::Str(s.clone())).unwrap_or(0.0),
    }
}

/// `_wp_admin_capture_action( $hook_name, $args, $skip )`: fires the action as `do_action()` does, capturing each
/// callback on its own, in the order they ran; the callbacks `skip` names (`_wp_admin_callback_name()`) do not run. The
/// `all` listeners run first (their output discarded); the priorities are read again before each next one, and the
/// callbacks of a priority run from a copy taken when it starts. True with them when a callback's `exit` is ending the
/// script (nothing after it runs). With `stop`, a callback's die, redirect or exit ends the action there (as it ends the
/// request in `wp-admin/admin.php`), its own output left out.
pub(crate) fn capture_action(
    name: &str,
    args: &[Value],
    skip: &[&str],
    stop: bool,
) -> ActionCapture {
    count_action(name);
    let pushed = speedyspec_php::global_push("wp_current_filter", &Value::Str(name.to_owned()))
        .unwrap_or(false);
    let pop = || {
        if pushed {
            let _ = speedyspec_php::global_pop("wp_current_filter");
        }
    };
    let mut outputs = Vec::new();
    if hook_global_entry("wp_filter", "all").is_some() {
        let mut all = vec![Value::Str(name.to_owned())];
        all.extend_from_slice(args);
        let all = capture_callback(
            &Value::Str("_wp_call_all_hook".into()),
            &[list(all)],
            b"The all hook",
        );
        if all.ending {
            return ActionCapture {
                outputs,
                stopped: all.why,
                ending: true,
            };
        }
        if stop && all.why.is_some() {
            pop();
            return ActionCapture {
                outputs,
                stopped: all.why,
                ending: false,
            };
        }
    }
    // As do_action() passes them: an action without argument gives its callbacks an empty string.
    let passed: Vec<Value> = if args.is_empty() {
        vec![Value::Str(String::new())]
    } else {
        args.to_vec()
    };
    let mut done: Option<f64> = None;
    loop {
        let by_priority = hook_callbacks(name);
        let next = by_priority
            .iter()
            .filter(|(key, _)| done.is_none_or(|d| priority_number(key) > d))
            .min_by(|(a, _), (b, _)| priority_number(a).total_cmp(&priority_number(b)));
        let Some((priority, callbacks)) = next.cloned() else {
            break;
        };
        done = Some(priority_number(&priority));
        let Value::Array(callbacks) = callbacks.read().into_owned() else {
            continue;
        };
        for (_, entry) in callbacks {
            let Value::Array(entry) = entry.read().into_owned() else {
                continue;
            };
            let function = get(&entry, &Key::Str("function".into()))
                .cloned()
                .unwrap_or(Value::Null);
            let accepted = get(&entry, &Key::Str("accepted_args".into()))
                .map_or(1, php_int)
                .clamp(0, passed.len() as i64) as usize;
            let callback = callback_name(&function);
            if skip.iter().any(|s| s.as_bytes() == callback.as_slice()) {
                continue;
            }
            let mut label = b"Callback ".to_vec();
            label.extend_from_slice(&callback);
            let captured = capture_callback(&function, &passed[..accepted], &label);
            if stop && captured.why.is_some() {
                if !captured.ending {
                    pop();
                }
                return ActionCapture {
                    outputs,
                    stopped: captured.why,
                    ending: captured.ending,
                };
            }
            outputs.push(captured.output);
            if captured.ending {
                return ActionCapture {
                    outputs,
                    stopped: captured.why,
                    ending: true,
                };
            }
        }
    }
    pop();
    ActionCapture {
        outputs,
        stopped: None,
        ending: false,
    }
}

/// Runs one isolated callback: given it, what it is passed and a label for the log; its value, `None` when it failed.
pub(crate) type IsolatedRun<'a> = dyn FnMut(&Value, &[Value], &[u8]) -> Option<Value> + 'a;

/// What [`apply_isolated`] gave: the filtered value, and whether an `exit` is ending the script (nothing after it
/// ran).
pub(crate) struct IsolatedFilter {
    pub(crate) value: Value,
    pub(crate) ending: bool,
}

/// `apply_filters( $name, ...$args )` with each callback isolated, as `_wp_admin_list_table_replace_hooks( [ $name ],
/// true, $around )` runs them: `run` calls one callback (given it, what it is passed and a label for the log) and
/// answers its value, or `None` when the callback failed, and the value then passes on unchanged. Each callback is
/// passed the value so far and the other arguments, at least one (`max( 1, accepted_args )`). The `all` listeners run
/// first (their output discarded); the priorities are read again before each next one, as [`capture_action`] reads
/// them.
pub(crate) fn apply_isolated(
    name: &str,
    args: &[Value],
    run: &mut IsolatedRun<'_>,
) -> IsolatedFilter {
    let mut value = args.first().cloned().unwrap_or(Value::Null);
    let pushed = speedyspec_php::global_push("wp_current_filter", &Value::Str(name.to_owned()))
        .unwrap_or(false);
    let pop = || {
        if pushed {
            let _ = speedyspec_php::global_pop("wp_current_filter");
        }
    };
    if hook_global_entry("wp_filter", "all").is_some() {
        let mut all = vec![Value::Str(name.to_owned())];
        all.extend_from_slice(args);
        let all = capture_callback(
            &Value::Str("_wp_call_all_hook".into()),
            &[list(all)],
            b"The all hook",
        );
        if all.ending {
            return IsolatedFilter {
                value,
                ending: true,
            };
        }
    }
    let mut done: Option<f64> = None;
    loop {
        let by_priority = hook_callbacks(name);
        let next = by_priority
            .iter()
            .filter(|(key, _)| done.is_none_or(|d| priority_number(key) > d))
            .min_by(|(a, _), (b, _)| priority_number(a).total_cmp(&priority_number(b)));
        let Some((priority, callbacks)) = next.cloned() else {
            break;
        };
        done = Some(priority_number(&priority));
        let Value::Array(callbacks) = callbacks.read().into_owned() else {
            continue;
        };
        for (_, entry) in callbacks {
            let Value::Array(entry) = entry.read().into_owned() else {
                continue;
            };
            let function = get(&entry, &Key::Str("function".into()))
                .cloned()
                .unwrap_or(Value::Null);
            let mut passed = vec![value.clone()];
            passed.extend_from_slice(args.get(1..).unwrap_or_default());
            let accepted = get(&entry, &Key::Str("accepted_args".into()))
                .map_or(1, php_int)
                .clamp(1, passed.len().max(1) as i64) as usize;
            passed.truncate(accepted);
            let mut label = b"The ".to_vec();
            label.extend_from_slice(name.as_bytes());
            label.extend_from_slice(b" callback ");
            label.extend_from_slice(&callback_name(&function));
            if let Some(filtered) = run(&function, &passed, &label) {
                value = filtered;
            }
            if exit_pending() {
                return IsolatedFilter {
                    value,
                    ending: true,
                };
            }
        }
    }
    pop();
    IsolatedFilter {
        value,
        ending: false,
    }
}
