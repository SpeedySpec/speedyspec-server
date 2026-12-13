//! The one exit path of admin-php: what an admin API request answers when plugin code calls `exit` under it.
//!
//! An `exit` below a native function cannot be handed back to the code that called the plugin: the runtime carries
//! it up and the script ends, and PHP's request shutdown would then flush whatever the plugin left buffered as the
//! response. A shutdown function, registered once per request by whoever runs plugin code that may exit, answers
//! with JSON instead, after discarding the buffers:
//!
//! - a classic screen that exited ([`latch`], from [`crate::classic`]): its answer for the parts captured so far,
//!   the interrupted hook's partial output included, as WordPress would have printed them;
//! - a classic screen's hook that exited while a shell route ran it: the route's answer ([`set_screen_answer`]), else
//!   the environment's own (a page's screen callback that exited outside a scope: the default answer);
//! - a page's data callback that exited ([`crate::callables`]): the answer its caller set ([`set_data_answer`]: the
//!   router's whole answer with no data), else that of a failed data callback, empty data (the reference has none:
//!   its `_wp_admin_capture_value()` lets an `exit` end the request);
//! - extension code that ended the request while the extension guard ran it ([`crate::extensions`]): the answer the
//!   route gave the guard ([`set_extension_answer`]), told whether the request ends on a fatal error or an `exit`, and
//!   the first redirect the code made (`_wp_admin_code_guard_shutdown()`);
//! - a request that ends while a route's answer guard is armed ([`arm_fatal_answer`]): that answer
//!   (`_wp_admin_plugin_answer_guard_shutdown()`). The guard is armed until the REST server reaches
//!   `rest_pre_serve_request` (the dispatch is over: no `exit` ended it) or is about to echo the answer
//!   (`rest_pre_echo_response`, where the reference closes it). The native Rust REST server fires the first and never
//!   the second, and sends its own (filtered) answer: a guard left armed would replace it at shutdown. Still armed at
//!   shutdown, the request ended before its answer was served, on a fatal error or on an uncaught `Error` (which this
//!   runtime ends a script with without recording it in `error_get_last()`). An `exit` in that window is answered
//!   too, where the reference leaves the request alone: PHP cannot tell it from an uncaught throwable at shutdown, and
//!   the JSON answer beats an empty or HTML body. Closing at `rest_pre_serve_request` leaves out one window the
//!   reference covers: a fatal error while WordPress's `serve_request()` embeds linked resources, after that filter;
//! - else a request that ended during the guarded `admin_init` ([`crate::admin_init_guard`]): the reference's 409
//!   `admin_init_redirect` error;
//! - else nothing: the request ended on its own terms.
//!
//! An exit during `dispatch()` never reaches `rest_pre_serve_request`, where the admin API's CORS answer is sent
//! (`speedyspec-rest-php`'s decorator), so for a `ss-admin-api/v1` request (`crate::admin_request`, which also knows
//! the request on `init`, before it is parsed) this path sends it itself: the allow list's
//! headers for an allowed `Origin`, none for any other, after taking back the `Access-Control-*` headers WordPress's
//! `serve_request()` sends to every origin; and `Vary: Origin` always.
//!
//! One documented break follows from discarding every buffer (`speedyspec-admin-parity`'s `breaks.json`,
//! `extensions/plugins-activate-exit`): the reference's `_wp_admin_code_guard_shutdown()` discards only the buffers
//! opened since its guard was armed, so a plugin that prints and exits while it activates gets its text sent ahead of
//! the JSON. Here the answer is the JSON alone, which the admin site can always parse.
//!
//! Pattern: Strategy (the answer a screen run latches is the environment's [`ExitAnswer`]).

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use speedyspec_admin::cors::CorsPolicy;
use speedyspec_admin_extensions::{GuardEnding, GuardExitAnswer};
use speedyspec_admin_shell::{DataExitAnswer, ScreenExitAnswer};
use speedyspec_hooks::Value;
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_php::native::NativeError;

use crate::classic::capture::{ob_level, php};
use crate::wp::{php_bytes, text_of, truthy};

/// The shutdown function.
pub(crate) const EXIT_HANDLER: &str = "_wp_admin_exit_handler";

/// Builds a classic screen's answer from the parts captured so far (`(hook, html)` in the order they ran): the HTTP
/// status and the JSON body (the shell's [`ScreenExitAnswer`]).
pub type ExitAnswer = ScreenExitAnswer;

/// The default [`ExitAnswer`]: `200 {"exited": true, "parts": [{"hook", "html"}, …]}`.
pub fn default_exit_answer() -> ExitAnswer {
    Rc::new(|parts| {
        let parts = parts
            .iter()
            .map(|(hook, html)| {
                Neutral::map([
                    ("hook", Neutral::String(hook.clone())),
                    ("html", Neutral::String(html.clone())),
                ])
            })
            .collect();
        (
            200,
            Neutral::map([
                ("exited", Neutral::Bool(true)),
                ("parts", Neutral::List(parts)),
            ]),
        )
    })
}

/// A classic screen that exited, waiting for the shutdown function.
pub(crate) struct Latched {
    /// `ob_get_level()` when the screen was entered: what is buffered above it is the interrupted hook's output.
    pub(crate) level: i64,
    /// The hook that was running, when one was.
    pub(crate) hook: Option<String>,
    pub(crate) parts: Vec<(String, String)>,
    pub(crate) answer: ExitAnswer,
}

thread_local! {
    static REGISTERED: Cell<bool> = const { Cell::new(false) };
    static LATCHED: RefCell<Option<Latched>> = const { RefCell::new(None) };
    static DATA_ANSWER: RefCell<Option<DataExitAnswer>> = const { RefCell::new(None) };
    static SCREEN_ANSWER: RefCell<Option<ScreenExitAnswer>> = const { RefCell::new(None) };
    static EXITING: Cell<bool> = const { Cell::new(false) };
    /// A Settings API section or field callback exited under a classic screen: the screen latches its own answer.
    static SECTION_EXIT: Cell<bool> = const { Cell::new(false) };
    /// The extension guard's answer while it runs extension code, and the redirect that code made before an exit.
    static EXTENSION: RefCell<Option<ExtensionExit>> = const { RefCell::new(None) };
    /// The answer guard's answer, once armed.
    static ARMED: RefCell<Option<(u16, Neutral)>> = const { RefCell::new(None) };
    /// Whether the answer guard's REST server callbacks are on their filters in this request.
    static GUARD_HOOKED: Cell<bool> = const { Cell::new(false) };
}

/// The answer guard's `rest_pre_echo_response` callback.
pub(crate) const ANSWER_GUARD_ECHO: &str = "_wp_admin_answer_guard_echo";
/// The answer guard's `rest_pre_serve_request` callback.
pub(crate) const ANSWER_GUARD_SERVE: &str = "_wp_admin_answer_guard_serve";

/// The extension guard's part of the exit path: the answer the route gave it, and the first redirect the guarded code
/// made (known once the guard saw the code end the script).
#[derive(Clone)]
pub(crate) struct ExtensionExit {
    pub(crate) answer: GuardExitAnswer,
    pub(crate) redirected: Option<String>,
}

/// Sets the extension guard's answer (`None`: the guard is disarmed), giving the one it replaces (a guard run inside
/// another puts the outer one's back).
pub(crate) fn set_extension_answer(exit: Option<ExtensionExit>) -> Option<ExtensionExit> {
    EXTENSION.with(|e| std::mem::replace(&mut *e.borrow_mut(), exit))
}

/// Keeps the first redirect the guarded code made, for the extension guard's answer at shutdown.
pub(crate) fn set_extension_redirect(redirected: Option<String>) {
    EXTENSION.with(|e| {
        if let Some(exit) = e.borrow_mut().as_mut() {
            exit.redirected = redirected;
        }
    });
}

/// Arms the answer guard: a request that ends before the REST server sends its answer answers `status` with `body`.
/// The guard's callbacks go on `rest_pre_echo_response` and `rest_pre_serve_request` (last) once per request.
pub(crate) fn arm_fatal_answer(status: u16, body: Neutral) {
    ARMED.with(|a| *a.borrow_mut() = Some((status, body)));
    if GUARD_HOOKED.with(Cell::get) {
        return;
    }
    let hooked = [
        ("rest_pre_echo_response", ANSWER_GUARD_ECHO, 1),
        ("rest_pre_serve_request", ANSWER_GUARD_SERVE, 4),
    ]
    .iter()
    .all(|(hook, callback, accepted)| {
        crate::wp::call(
            "add_filter",
            &[
                Value::Str((*hook).into()),
                Value::Str((*callback).into()),
                Value::Int(i64::MAX),
                Value::Int(*accepted),
            ],
        )
        .is_ok()
    });
    GUARD_HOOKED.with(|h| h.set(hooked));
}

/// The answer guard is done: its answer is not sent.
fn disarm() {
    ARMED.with(|a| *a.borrow_mut() = None);
}

/// `_wp_admin_answer_guard_echo( $result )`: the REST server is about to echo the answer; the guard is closed and
/// the result is returned unchanged.
pub(crate) fn answer_guard_echo(args: &[Value]) -> Result<Value, NativeError> {
    disarm();
    Ok(args.first().cloned().unwrap_or(Value::Null))
}

/// `_wp_admin_answer_guard_serve( $served, $result, $request, $server )`: the REST server is serving the answer, so
/// the dispatch ended without an `exit` and the guard is closed, whether the answer is served by a callback, as a
/// `HEAD` request, by the native REST server (which fires no `rest_pre_echo_response`) or echoed next; `$served` is
/// returned unchanged.
pub(crate) fn answer_guard_serve(args: &[Value]) -> Result<Value, NativeError> {
    disarm();
    Ok(args.first().cloned().unwrap_or(Value::Bool(false)))
}

/// PHP's error types that end a request (`_wp_admin_fatal_error_types()`): `E_ERROR`, `E_PARSE`, `E_CORE_ERROR`,
/// `E_COMPILE_ERROR`, `E_USER_ERROR`, `E_RECOVERABLE_ERROR`.
const FATAL_ERROR_TYPES: [i64; 6] = [1, 4, 16, 64, 256, 4096];

/// Whether the request ends on a fatal error: `error_get_last()`'s type is one of [`FATAL_ERROR_TYPES`].
fn ending_on_fatal_error() -> bool {
    let Some(Value::Array(last)) = try_call("error_get_last", &[]).map(|v| v.read().into_owned())
    else {
        return false;
    };
    crate::php_array::get(&last, &speedyspec_hooks::Key::Str("type".into()))
        .map(crate::wp::php_int)
        .is_some_and(|kind| FATAL_ERROR_TYPES.contains(&kind))
}

/// Notes that plugin code called `exit` and the script is ending: nothing calls into PHP until it has.
pub(crate) fn note_exiting() {
    EXITING.with(|e| e.set(true));
}

/// Whether plugin code called `exit` under a classic screen and the script is ending.
pub(crate) fn exiting() -> bool {
    EXITING.with(Cell::get)
}

/// Notes that a Settings API section or field callback the settings screens rendered called `exit`: the script is
/// ending ([`note_exiting`]), and the classic screen it ran under answers, as for one of its own hooks. Other exits
/// noted under a screen (an extension's bulk handler) keep the answer their own run set.
pub(crate) fn note_section_exit() {
    note_exiting();
    SECTION_EXIT.with(|e| e.set(true));
}

/// Whether a Settings API callback exited since the last call, clearing it (the classic screen latches once).
pub(crate) fn take_section_exit() -> bool {
    SECTION_EXIT.with(|e| e.replace(false))
}

/// Sets what builds the request's answer if a classic screen's hook exits while a shell route runs it (`None`: the
/// classic environment's own answer).
pub(crate) fn set_screen_answer(answer: Option<ScreenExitAnswer>) {
    SCREEN_ANSWER.with(|a| *a.borrow_mut() = answer);
}

/// What the route running a classic screen set to build its answer, if anything.
pub(crate) fn screen_answer() -> Option<ScreenExitAnswer> {
    SCREEN_ANSWER.with(|a| a.borrow().clone())
}

/// Sets what builds the request's answer if a page's data callback exits (`None`: empty data).
pub(crate) fn set_data_answer(answer: Option<DataExitAnswer>) {
    DATA_ANSWER.with(|a| *a.borrow_mut() = answer);
}

/// What builds the answer of a request whose page data callback exited: what the caller set, else empty data. The
/// latch keeps it, and the shutdown function builds the answer (PHP runs normally there; while the exit unwinds it
/// cannot be called into).
pub(crate) fn data_answer() -> DataExitAnswer {
    DATA_ANSWER
        .with(|a| a.borrow().clone())
        .unwrap_or_else(|| Rc::new(|| (200, Neutral::map(Vec::<(String, Neutral)>::new()))))
}

/// Registers the shutdown function, once per request.
pub(crate) fn ensure_handler() -> Result<(), NativeError> {
    if REGISTERED.with(Cell::get) {
        return Ok(());
    }
    crate::wp::call(
        "register_shutdown_function",
        &[Value::Str(EXIT_HANDLER.into())],
    )?;
    REGISTERED.with(|r| r.set(true));
    Ok(())
}

/// Makes `latched` the request's answer (the first screen to exit wins).
pub(crate) fn latch(latched: Latched) {
    LATCHED.with(|l| {
        let mut l = l.borrow_mut();
        if l.is_none() {
            *l = Some(latched);
        }
    });
}

/// Forgets the request's registration and answer.
pub(crate) fn request_end() {
    REGISTERED.with(|r| r.set(false));
    LATCHED.with(|l| l.borrow_mut().take());
    DATA_ANSWER.with(|a| a.borrow_mut().take());
    SCREEN_ANSWER.with(|a| a.borrow_mut().take());
    EXITING.with(|e| e.set(false));
    SECTION_EXIT.with(|e| e.set(false));
    EXTENSION.with(|e| e.borrow_mut().take());
    ARMED.with(|a| a.borrow_mut().take());
    GUARD_HOOKED.with(|h| h.set(false));
}

/// Closes every buffer above `level`, giving what they held, outer buffer first.
fn drain_above(level: i64) -> Vec<u8> {
    let mut chunks = Vec::new();
    while ob_level().is_some_and(|now| now > level) {
        match php("ob_get_clean", &[]) {
            Ok(held) => chunks.push(php_bytes(&held)),
            Err(_) => break,
        }
    }
    chunks.into_iter().rev().flatten().collect()
}

/// The answer, if the request ended where one is owed.
fn answer() -> Result<Option<(u16, Value)>, NativeError> {
    if let Some(latched) = LATCHED.with(|l| l.borrow_mut().take()) {
        let printed = drain_above(latched.level);
        let mut parts = latched.parts;
        if let Some(hook) = latched.hook {
            let printed = String::from_utf8_lossy(&printed).into_owned();
            // A hook whose earlier callbacks were captured (capture_action) keeps one part.
            match parts.last_mut() {
                Some((last, html)) if *last == hook => html.push_str(&printed),
                _ => parts.push((hook, printed)),
            }
        }
        let (status, body) = (latched.answer)(&parts);
        return Ok(Some((status, json_value(&body))));
    }
    let fatal = ending_on_fatal_error();
    if let Some(exit) = EXTENSION.with(|e| e.borrow_mut().take()) {
        let ending = if fatal {
            GuardEnding::Fatal
        } else {
            GuardEnding::Exited {
                redirected: exit.redirected,
            }
        };
        if let Some((status, body)) = (exit.answer)(&ending) {
            return Ok(Some((status, json_value(&body))));
        }
    }
    // Still armed: the request ended before the REST server sent its answer.
    if let Some((status, body)) = ARMED.with(|a| a.borrow_mut().take()) {
        return Ok(Some((status, json_value(&body))));
    }
    let error = crate::admin_init_guard::exit_response()?;
    Ok((!matches!(error, Value::Null)).then_some((409, error)))
}

/// A neutral value as the PHP value `json_encode()` prints as it: an empty map is an object (`{}`), not `[]`.
pub(crate) fn json_value(value: &Neutral) -> Value {
    match value {
        Neutral::Map(map) if map.is_empty() => {
            try_call("json_decode", &[Value::Str("{}".into())]).unwrap_or(Value::Array(Vec::new()))
        }
        Neutral::Map(map) => Value::Array(
            map.iter()
                .map(|(k, v)| (crate::php_array::key_of_str(k), json_value(v)))
                .collect(),
        ),
        Neutral::List(items) => crate::php_array::list(items.iter().map(json_value).collect()),
        other => crate::convert::to_php(other),
    }
}

/// `$name( ...$args )`, its failure ignored (a WordPress helper the release may not have).
fn try_call(name: &str, args: &[Value]) -> Option<Value> {
    php(name, args).ok()
}

/// Every `Access-Control-*` header an admin API answer may carry: none is left for an origin that is not allowed.
const CORS_HEADERS: [&str; 6] = [
    "Access-Control-Allow-Origin",
    "Access-Control-Allow-Credentials",
    "Access-Control-Allow-Headers",
    "Access-Control-Allow-Methods",
    "Access-Control-Expose-Headers",
    "Access-Control-Max-Age",
];

/// The request's `Origin` header, read through the compiler so the JIT `$_SERVER` is filled.
fn origin() -> Option<String> {
    match speedyspec_php::eval(
        "speedyspec://admin/exit-origin",
        "return $_SERVER['HTTP_ORIGIN'] ?? null;",
    ) {
        Ok(Value::Str(origin)) => Some(origin),
        _ => None,
    }
}

/// The admin API's CORS answer for the request's `Origin`, in place of whatever `Access-Control-*` was sent.
fn send_cors(cors: &CorsPolicy) {
    for name in CORS_HEADERS {
        try_call("header_remove", &[Value::Str(name.into())]);
    }
    for (name, value) in cors.response_headers(origin().as_deref()) {
        // `Vary` is appended to, as WordPress does; the others replace.
        let replace = !name.eq_ignore_ascii_case("Vary");
        try_call(
            "header",
            &[Value::Str(format!("{name}: {value}")), Value::Bool(replace)],
        );
    }
}

/// `_wp_admin_exit_handler()`: answers a request that ended where an answer is owed with its JSON, discarding what
/// was buffered, with the admin API's CORS answer (`cors`) for a `ss-admin-api/v1` request; nothing when no answer is
/// owed, or when the response has already started.
pub(crate) fn exit_handler(cors: &CorsPolicy) -> Result<Value, NativeError> {
    // PHP runs normally again here: the answer may call into it.
    EXITING.with(|e| e.set(false));
    let Some((status, body)) = answer()? else {
        return Ok(Value::Null);
    };
    // Whatever was buffered is the plugin's page, not the API's answer. Then the headers check, in the reference's
    // order (`_wp_admin_admin_init_exit_handler()`).
    drain_above(0);
    if try_call("headers_sent", &[]).is_none_or(|sent| truthy(&sent)) {
        return Ok(Value::Null);
    }
    try_call("header_remove", &[Value::Str("Location".into())]);
    if crate::admin_request::is_admin_api_request() {
        send_cors(cors);
    }
    if try_call("status_header", &[Value::Int(i64::from(status))]).is_none() {
        try_call("http_response_code", &[Value::Int(i64::from(status))]);
    }
    let charset = try_call("get_option", &[Value::Str("blog_charset".into())])
        .map(|c| text_of(&c))
        .filter(|c| !c.is_empty())
        .unwrap_or_else(|| "UTF-8".into());
    try_call(
        "header",
        &[Value::Str(format!(
            "Content-Type: application/json; charset={charset}"
        ))],
    );
    try_call("nocache_headers", &[]);
    let json = try_call("wp_json_encode", std::slice::from_ref(&body))
        .or_else(|| try_call("json_encode", &[body]))
        .unwrap_or(Value::Str("null".into()));
    try_call("printf", &[Value::Str("%s".into()), json]);
    Ok(Value::Null)
}

/// Test only: see `auth::soil`.
#[cfg(test)]
pub(crate) fn soil(dirty: bool) -> bool {
    if dirty {
        REGISTERED.with(|r| r.set(true));
        latch(Latched {
            level: 1,
            hook: None,
            parts: Vec::new(),
            answer: default_exit_answer(),
        });
        set_data_answer(Some(Rc::new(|| (200, Neutral::Null))));
        set_screen_answer(Some(default_exit_answer()));
        note_exiting();
        set_extension_answer(Some(ExtensionExit {
            answer: Rc::new(|_| None),
            redirected: Some("/x".into()),
        }));
        ARMED.with(|a| *a.borrow_mut() = Some((500, Neutral::Null)));
        GUARD_HOOKED.with(|h| h.set(true));
    }
    !REGISTERED.with(Cell::get)
        && LATCHED.with(|l| l.borrow().is_none())
        && DATA_ANSWER.with(|a| a.borrow().is_none())
        && screen_answer().is_none()
        && !exiting()
        && EXTENSION.with(|e| e.borrow().is_none())
        && ARMED.with(|a| a.borrow().is_none())
        && !GUARD_HOOKED.with(Cell::get)
}
