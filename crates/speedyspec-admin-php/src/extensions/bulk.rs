//! [`PhpBulkActions`]: the plugins' bulk handlers run as `wp_admin_bulk_in_screen( 'plugins', … )` runs them
//! (`wp-includes/admin/post-actions.php`), each callback isolated as `_wp_admin_list_table_replace_hooks( …, true,
//! $around )` isolates it.

use speedyspec_admin_contracts::{Interrupted, ScreenScope};
use speedyspec_admin_extensions::{BulkActions, BulkOutcome, GuardExitAnswer};
use speedyspec_hooks::{Key, Value};

use crate::classic::capture::{
    callback_name, exit_pending, hook_callbacks, hook_global_entry, log_failure, ob_level, php,
    priority_number, unwind_to,
};
use crate::classic::die::Interception;
use crate::exit_answer::{
    ExtensionExit, ensure_handler, exiting, note_exiting, set_extension_answer,
};
use crate::php_array::{get, list};
use crate::wp::{is_string, php_int, text_of};

/// The filter the plugins' bulk handlers are on.
const HOOK: &str = "handle_bulk_actions-plugins";

/// Runs `apply_filters( 'handle_bulk_actions-plugins', $location, $action, $plugins )` as the reference's
/// `wp_admin_bulk_in_screen()` does, in the classic `plugins` screen the caller entered (which set the request URI to
/// the list's address and restores it):
///
/// - each callback runs on its own, with `wp_die()` intercepted and `wp_redirect()` throwing (phase 2's one
///   interception): one that throws or dies fails alone, and the location passes on unchanged; one that redirects
///   stops there, and the first location is kept as [`BulkOutcome::redirect`], never sent;
/// - what the callbacks print is discarded;
/// - a callback's `exit` (or a fatal error ending the script) is [`BulkOutcome::exited`]: the request is answered at
///   shutdown, on the one exit path, by the exit answer the run was given; nothing calls into PHP after it.
///
/// The `all` listeners run first, isolated as well. The priorities are read again before each next one, as
/// `WP_Hook` reads them.
pub struct PhpBulkActions;

/// How one isolated callback ended.
enum Ran {
    Returned(Value),
    Failed(Option<Interrupted>),
    /// It exited, and the script is ending.
    Ending,
}

/// Runs `callback` with `args` on its own: inside its own output buffer (discarded), `wp_die()` and `wp_redirect()`
/// intercepted.
fn isolated(callback: &Value, args: &[Value], label: &[u8]) -> Ran {
    // Unintercepted, a die or redirect would end the request: the callback does not run.
    let Ok(interception) = Interception::begin(true) else {
        return Ran::Failed(None);
    };
    let Some(level) = ob_level() else {
        return Ran::Failed(None);
    };
    if php("ob_start", &[]).is_err() {
        return Ran::Failed(None);
    }
    let result = speedyspec_php::call_catching(callback, args);
    if exit_pending() {
        return Ran::Ending;
    }
    unwind_to(level);
    match result {
        Ok(value) => Ran::Returned(value),
        Err(failure) => {
            log_failure(label, &failure);
            Ran::Failed(interception.take())
        }
    }
}

impl BulkActions for PhpBulkActions {
    fn run(
        &self,
        scope: &dyn ScreenScope,
        location: &str,
        action: &str,
        plugins: &[String],
        exit_answer: GuardExitAnswer,
    ) -> BulkOutcome {
        let unchanged = BulkOutcome {
            location: Some(location.to_owned()),
            redirect: None,
            exited: false,
        };
        if scope.exited() || exiting() {
            return BulkOutcome {
                exited: true,
                ..unchanged
            };
        }
        // Unanswered, an exit would send what the handlers printed: they do not run.
        if ensure_handler().is_err() {
            return unchanged;
        }
        let outer = set_extension_answer(Some(ExtensionExit {
            answer: exit_answer,
            redirected: None,
        }));
        let pushed = speedyspec_php::global_push("wp_current_filter", &Value::Str(HOOK.into()))
            .unwrap_or(false);
        let outcome = run_handlers(location, action, plugins);
        if outcome.exited {
            // The script is ending: the answer stays set for the shutdown function.
            note_exiting();
            return outcome;
        }
        if pushed {
            let _ = speedyspec_php::global_pop("wp_current_filter");
        }
        set_extension_answer(outer);
        outcome
    }
}

/// The filter's callbacks, each isolated, the value threaded through those that return.
fn run_handlers(location: &str, action: &str, plugins: &[String]) -> BulkOutcome {
    let mut value = Value::Str(location.to_owned());
    let action = Value::Str(action.to_owned());
    let plugins = list(plugins.iter().map(|p| Value::Str(p.clone())).collect());
    let mut redirect: Option<String> = None;
    let ended = |value: Value, redirect: Option<String>| BulkOutcome {
        location: is_string(&value).then(|| text_of(&value)),
        redirect,
        exited: true,
    };
    if hook_global_entry("wp_filter", "all").is_some() {
        let all = list(vec![
            Value::Str(HOOK.into()),
            value.clone(),
            action.clone(),
            plugins.clone(),
        ]);
        if let Ran::Ending = isolated(
            &Value::Str("_wp_call_all_hook".into()),
            &[all],
            b"The all hook",
        ) {
            return ended(value, redirect);
        }
    }
    let mut done: Option<f64> = None;
    loop {
        let by_priority = hook_callbacks(HOOK);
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
            // As the isolated wrapper is registered: at least the filtered value.
            let accepted = get(&entry, &Key::Str("accepted_args".into()))
                .map_or(1, php_int)
                .clamp(1, 3) as usize;
            let args = [value.clone(), action.clone(), plugins.clone()];
            let mut label = b"The handle_bulk_actions-plugins callback ".to_vec();
            label.extend_from_slice(&callback_name(&function));
            match isolated(&function, &args[..accepted], &label) {
                Ran::Returned(returned) => value = returned,
                Ran::Failed(Some(Interrupted::Redirect { location, .. })) => {
                    redirect.get_or_insert(location);
                }
                Ran::Failed(_) => {}
                Ran::Ending => return ended(value, redirect),
            }
        }
    }
    BulkOutcome {
        location: is_string(&value).then(|| text_of(&value)),
        redirect,
        exited: false,
    }
}
