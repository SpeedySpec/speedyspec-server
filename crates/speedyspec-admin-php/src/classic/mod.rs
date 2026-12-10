//! The classic screen environment behind the `ClassicEnvironment` port: entering a classic screen as its GET (or as
//! a form's POST), running its hooks with what they print kept, and putting back everything entering it changed
//! (`wp_admin_enter_screen()` and its helpers in the reference's `screen-capture.php`).
//!
//! A screen's callbacks are plugin code: one that exits, dies, redirects or throws must leave nothing behind for the
//! next request on the same worker. Everything is restored when the [`ScreenScope`] drops, whatever happened inside:
//! the globals and superglobals, the previous current screen, the `wp_die()` handlers, and every output buffer opened
//! above the level at entry. Entering needs no `Screens` (a request that sets no screen, `wp-admin/admin-post.php`, runs
//! without the screen area); [`ScreenScope::set_screen`] answers `Unavailable { area: "screen" }` then.
//!
//! Patterns: Adapter ([`PhpClassicEnvironment`] behind the `ClassicEnvironment` port, over PHP's globals and the
//! `Screens` and `Dependencies` ports); Memento ([`snapshot::Snapshot`], restored in `Drop`); Strategy (the native
//! `wp_die()` handler, [`die`]).

pub(crate) mod assets;
pub(crate) mod capture;
pub(crate) mod die;
pub(crate) mod snapshot;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::rc::Rc;

use speedyspec_admin::text::urlencode;
use speedyspec_admin_contracts::{
    AdminError, CapturedAssets, CapturedOutput, ClassicEnvironment, FormPost, Interrupted,
    ScreenEntry, ScreenScope,
};
use speedyspec_container::Container;
use speedyspec_hooks::{Key, Value};
use speedyspec_operation_contracts::Value as Neutral;
use speedyspec_wp_screen_contracts::{ScreenInfo, Screens};
use speedyspec_wp_scripts_contracts::Dependencies;

use crate::convert::to_php;
use crate::exit_answer::{ExitAnswer, Latched, default_exit_answer};
use crate::php_array::{get, get_mut, key_of_str, push, set};
use crate::wp::{constant, is_string, php_bytes, php_string, text_of, truthy};
use capture::php;
use die::Interception;
use snapshot::Snapshot;

/// The classic screen environment, over PHP's globals and the screen and script registries.
#[derive(Clone)]
pub struct PhpClassicEnvironment {
    screens: Option<Rc<dyn Screens>>,
    scripts: Option<Rc<dyn Dependencies>>,
    styles: Option<Rc<dyn Dependencies>>,
    /// The detached admin's origin (`scheme://host[:port]`), when known: asset URLs are root-relative only when it is
    /// the site's, or unknown (no admin base: the site's own `/wp-admin/`) (Ruling R5).
    admin_origin: Option<String>,
    /// What a screen that exits answers (the shared exit answer, [`crate::exit_answer`]).
    exit_answer: ExitAnswer,
}

impl PhpClassicEnvironment {
    /// The environment over these ports; `None` is an area that is not converted yet.
    pub fn new(
        screens: Option<Rc<dyn Screens>>,
        scripts: Option<Rc<dyn Dependencies>>,
        styles: Option<Rc<dyn Dependencies>>,
    ) -> Self {
        PhpClassicEnvironment {
            screens,
            scripts,
            styles,
            admin_origin: None,
            exit_answer: default_exit_answer(),
        }
    }

    /// The environment over the ports bound in `container` (`SCREENS`, `SCRIPTS`, `STYLES`); an unbound one is
    /// `None`.
    pub fn from_container(container: &Container) -> Self {
        Self::new(
            container
                .make_port::<dyn Screens>(speedyspec_wp_screen_contracts::keys::SCREENS)
                .ok(),
            container
                .make_port::<dyn Dependencies>(speedyspec_wp_scripts_contracts::keys::SCRIPTS)
                .ok(),
            container
                .make_port::<dyn Dependencies>(speedyspec_wp_scripts_contracts::keys::STYLES)
                .ok(),
        )
    }

    /// The detached admin's origin: asset URLs on the site's origin are made root-relative only when it is the site's
    /// own. Unset, it is the origin of the request's accepted `X-SS-Admin-Base` ([`crate::request_admin_origin`]); with
    /// neither, the admin is the site's own `/wp-admin/` and those URLs are root-relative.
    pub fn with_admin_origin(mut self, origin: Option<String>) -> Self {
        self.admin_origin = origin;
        self
    }

    /// What the request answers when a screen's callback calls `exit` (default: [`default_exit_answer`]): built from
    /// the parts captured so far, the interrupted hook's partial output last.
    pub fn with_exit_answer(mut self, answer: ExitAnswer) -> Self {
        self.exit_answer = answer;
        self
    }
}

/// The generic failure of entering a screen (the plugin's error is only logged).
fn screen_failed() -> AdminError {
    AdminError::Handler {
        code: "ss_admin_screen_failed".into(),
        message: "A current_screen callback failed.".into(),
        status: 500,
    }
}

/// `addslashes()` on bytes: `'`, `"` and `\` escaped, NUL as `\0`.
fn add_slashes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for b in bytes {
        match b {
            b'\'' | b'"' | b'\\' => out.extend_from_slice(&[b'\\', *b]),
            0 => out.extend_from_slice(b"\\0"),
            _ => out.push(*b),
        }
    }
    out
}

/// `stripslashes()` on bytes.
fn strip_slashes(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            match bytes.get(i + 1) {
                Some(b'0') => out.push(0),
                Some(next) => out.push(*next),
                None => {}
            }
            i += 2;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    out
}

/// `wp_slash( $value )`: every string in it slashed, keys kept.
pub(crate) fn wp_slash(value: &Value) -> Value {
    match &*value.read() {
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|(k, v)| (k.clone(), wp_slash(v)))
                .collect(),
        ),
        v if is_string(v) => php_string(add_slashes(&php_bytes(v))),
        other => other.clone(),
    }
}

/// A query as the PHP array `$_GET` holds it, unslashed. A bracketed key (`n[0]`, `welcome[x]`, as a nested value
/// of a parsed query is carried in a string-only query) is nested again, as `parse_str()` nests it.
fn query_array(query: &BTreeMap<String, String>) -> Vec<(Key, Value)> {
    let mut out: Vec<(Key, Value)> = Vec::new();
    for (k, v) in query {
        let (base, path) = bracket_path(k);
        nest(&mut out, key_of_str(base), &path, Value::Str(v.clone()));
    }
    out
}

/// `a[b][c]` as `a` and `[b, c]`; a key with no complete bracket (or an empty name before it) is itself.
fn bracket_path(key: &str) -> (&str, Vec<&str>) {
    let Some(open) = key.find('[').filter(|&i| i > 0) else {
        return (key, Vec::new());
    };
    let mut path = Vec::new();
    let mut rest = &key[open..];
    while let Some(inner) = rest.strip_prefix('[') {
        let Some(end) = inner.find(']') else {
            return (key, Vec::new());
        };
        path.push(&inner[..end]);
        rest = &inner[end + 1..];
    }
    if !rest.is_empty() {
        return (key, Vec::new());
    }
    (&key[..open], path)
}

/// Sets `items[key][path...] = value`, making arrays on the way (`[]` appends).
fn nest(items: &mut Vec<(Key, Value)>, key: Key, path: &[&str], value: Value) {
    let Some((first, rest)) = path.split_first() else {
        set(items, key, value);
        return;
    };
    let mut inner = match get(items, &key) {
        Some(Value::Array(inner)) => inner.clone(),
        _ => Vec::new(),
    };
    let sub = if first.is_empty() {
        Key::Int(i64::try_from(inner.len()).unwrap_or(i64::MAX))
    } else {
        key_of_str(first)
    };
    nest(&mut inner, sub, rest, value);
    set(items, key, Value::Array(inner));
}

/// `build_query( urlencode_deep( $query ) )`: values encoded, keys as given, in the order given; a bracketed key of a
/// nested value (`n[0]`) as `_http_build_query()` writes it (`n%5B0%5D`).
fn build_query<'a>(query: impl IntoIterator<Item = (&'a String, &'a String)>) -> String {
    query
        .into_iter()
        .map(|(k, v)| {
            let key = if bracket_path(k).1.is_empty() {
                k.clone()
            } else {
                k.replace('[', "%5B").replace(']', "%5D")
            };
            format!("{key}={}", urlencode(v))
        })
        .collect::<Vec<_>>()
        .join("&")
}

/// `_wp_admin_screen_request_uri()`: the path of the screen's file in its admin area, with its query.
pub(crate) fn screen_request_uri<'a>(
    screen_id: &str,
    pagenow: &str,
    query: impl IntoIterator<Item = (&'a String, &'a String)>,
) -> String {
    let area = if screen_id.ends_with("-network") {
        "network_admin_url"
    } else if screen_id.ends_with("-user") {
        "user_admin_url"
    } else {
        "admin_url"
    };
    let url = php(area, &[Value::Str(pagenow.to_owned())])
        .map(|v| text_of(&v))
        .unwrap_or_default();
    // PHP_URL_PATH.
    let path = php("wp_parse_url", &[Value::Str(url), Value::Int(5)])
        .map(|v| text_of(&v))
        .unwrap_or_default();
    let query = build_query(query);
    if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    }
}

/// `$name( $argument )` is truthy; false when it cannot be called.
fn php_true(name: &str, argument: &str) -> bool {
    php(name, &[Value::Str(argument.to_owned())]).is_ok_and(|v| truthy(&v))
}

/// `_wp_admin_screen_globals()`: the `$pagenow` and `$hook_suffix` of a screen ID's classic screen.
pub(crate) fn screen_globals(screen_id: &str) -> (String, String) {
    let id = screen_id
        .strip_suffix("-network")
        .or_else(|| screen_id.strip_suffix("-user"))
        .unwrap_or(screen_id);
    let file = |name: &str| (format!("{name}.php"), format!("{name}.php"));
    if id == "dashboard" {
        return file("index");
    }
    if php_true("post_type_exists", id) {
        return file("post");
    }
    if let Some(maybe) = id.strip_prefix("edit-")
        && id != "edit-comments"
        && id != "edit-tags"
    {
        if php_true("taxonomy_exists", maybe) {
            return file("edit-tags");
        }
        if php_true("post_type_exists", maybe) {
            return file("edit");
        }
    }
    let plain = !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if plain && let Some(abspath) = constant("ABSPATH") {
        for folder in ["", "network/", "user/"] {
            if Path::new(&format!("{abspath}wp-admin/{folder}{id}.php")).is_file() {
                return file(id);
            }
        }
    }
    ("admin.php".into(), id.to_owned())
}

/// One posted field into a PHP array as PHP registers it (`php_register_variable_ex()`): leading spaces dropped,
/// `.` and ` ` in the name made `_`, `name[a][]` nested, an unclosed `[` kept as `_` and text.
fn register_variable(into: &mut Vec<(Key, Value)>, name: &[u8], value: Value) {
    const MAX_NESTING: usize = 64;
    let name: Vec<u8> = name.iter().copied().skip_while(|b| *b == b' ').collect();
    let open = name.iter().position(|b| *b == b'[');
    let mut base: Vec<u8> = name[..open.unwrap_or(name.len())]
        .iter()
        .map(|b| if *b == b' ' || *b == b'.' { b'_' } else { *b })
        .collect();
    let mut indexes: Vec<Option<Vec<u8>>> = Vec::new();
    if let Some(open) = open {
        let mut at = open;
        loop {
            let rest = &name[at + 1..];
            let Some(close) = rest.iter().position(|b| *b == b']') else {
                if indexes.is_empty() {
                    // Not an index: the `[` and what follows belong to the name.
                    base.push(b'_');
                    base.extend_from_slice(rest);
                }
                break;
            };
            let index = &rest[..close];
            indexes.push((!index.is_empty()).then(|| index.to_vec()));
            at += close + 2;
            if name.get(at) != Some(&b'[') {
                break;
            }
        }
    }
    if base.is_empty() || indexes.len() > MAX_NESTING {
        return;
    }
    let key_of = |bytes: &[u8]| key_of_str(&String::from_utf8_lossy(bytes));
    let base = key_of(&base);
    if indexes.is_empty() {
        set(into, base, value);
        return;
    }
    fn place(slot: &mut Vec<(Key, Value)>, key: Option<Key>, rest: &[Option<Key>], value: Value) {
        let Some((next, deeper)) = rest.split_first() else {
            match key {
                Some(key) => set(slot, key, value),
                None => push(slot, value),
            }
            return;
        };
        let key = match key {
            Some(key) => key,
            None => {
                push(slot, Value::Array(Vec::new()));
                slot.last().map(|(k, _)| k.clone()).unwrap_or(Key::Int(0))
            }
        };
        if !matches!(get(slot, &key), Some(Value::Array(_))) {
            set(slot, key.clone(), Value::Array(Vec::new()));
        }
        if let Some(Value::Array(inner)) = get_mut(slot, &key) {
            place(inner, next.clone(), deeper, value);
        }
    }
    let keys: Vec<Option<Key>> = indexes.iter().map(|i| i.as_deref().map(key_of)).collect();
    place(into, Some(base), &keys, value);
}

/// `$_POST` of a form's fields, unslashed.
fn form_array(form: &FormPost) -> Vec<(Key, Value)> {
    let mut post = Vec::new();
    for (name, value) in &form.fields {
        register_variable(&mut post, name.as_bytes(), Value::Str(value.clone()));
    }
    post
}

impl ClassicEnvironment for PhpClassicEnvironment {
    fn enter(
        &self,
        entry: &ScreenEntry,
        post: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        // No screen is needed to enter: a request that sets none (`wp-admin/admin-post.php`) runs without the screen
        // area, and `set_screen` answers it unavailable.
        let screens = self.screens.clone();
        let level = capture::ob_level().ok_or_else(screen_failed)?;
        // A callback that exits under the admin API's native callback is answered by the shutdown function.
        crate::exit_answer::ensure_handler().map_err(|_| screen_failed())?;
        let previous = screens.as_ref().and_then(|screens| screens.current());
        let snapshot = Snapshot::take();
        // From here on, dropping the scope puts everything back.
        let mut scope = PhpScreenScope {
            screen_id: entry.screen_id.clone(),
            query: BTreeMap::new(),
            hook_suffix: String::new(),
            snapshot: Some(snapshot),
            die: None,
            level,
            screens,
            previous,
            scripts: self.scripts.clone(),
            styles: self.styles.clone(),
            // Set by the caller, or the request's accepted `X-SS-Admin-Base`.
            admin_origin: self
                .admin_origin
                .clone()
                .or_else(crate::hosting::request_admin_origin),
            exit_answer: RefCell::new(self.exit_answer.clone()),
            parts: RefCell::new(Vec::new()),
            exited: RefCell::new(None),
        };
        scope.die = Some(Interception::begin(false).map_err(|_| screen_failed())?);

        // The request's query: the screen's, with a form's query over it.
        let mut classic = entry.query.clone();
        if let Some(form) = post {
            classic.extend(form.query.iter().map(|(k, v)| (k.clone(), v.clone())));
        }
        let mut get_items = query_array(&classic);
        // determine_locale() reads it: a request made in the user's locale keeps it.
        if !classic.contains_key("_locale")
            && let Some(Value::Array(request_get)) = speedyspec_php::global("_GET")
            && let Some(locale) = get(&request_get, &Key::Str("_locale".into()))
            && is_string(locale)
        {
            set(
                &mut get_items,
                Key::Str("_locale".into()),
                php_string(strip_slashes(&php_bytes(locale))),
            );
        }
        // As wp_magic_quotes() leaves them: slashed.
        let get_value = wp_slash(&Value::Array(get_items));
        let (post_value, request_value, method) = match post {
            None => (Value::Array(Vec::new()), get_value.clone(), "GET"),
            Some(form) => {
                let posted = wp_slash(&Value::Array(form_array(form)));
                let merged = php("array_merge", &[get_value.clone(), posted.clone()])
                    .map_err(|_| screen_failed())?;
                (posted, merged, "POST")
            }
        };
        for (name, value) in [
            ("_GET", &get_value),
            ("_POST", &post_value),
            ("_REQUEST", &request_value),
        ] {
            speedyspec_php::set_global(name, value).map_err(|_| screen_failed())?;
        }

        let (mut pagenow, mut hook_suffix) = screen_globals(&entry.screen_id);
        // As wp-admin/admin.php sets it.
        let mut plugin_page = match classic.get("page") {
            Some(page) => {
                php("plugin_basename", &[Value::Str(page.clone())]).unwrap_or(Value::Null)
            }
            None => Value::Null,
        };
        if let Some(value) = &entry.pagenow {
            pagenow = value.clone();
        }
        if let Some(value) = &entry.hook_suffix {
            hook_suffix = value.clone();
        }
        if let Some(value) = &entry.plugin_page {
            plugin_page = Value::Str(value.clone());
        }
        let mut globals = vec![
            ("pagenow", Value::Str(pagenow.clone())),
            ("hook_suffix", Value::Str(hook_suffix.clone())),
            ("plugin_page", plugin_page),
        ];
        if let Some(page_hook) = &entry.page_hook {
            globals.push(("page_hook", Value::Str(page_hook.clone())));
        }
        for (name, value) in [
            ("title", &entry.title),
            ("parent_file", &entry.parent_file),
            ("submenu_file", &entry.submenu_file),
            // As wp-admin/admin.php sets it before set_current_screen(), which then sets it from the screen.
            ("typenow", &entry.typenow),
        ] {
            if let Some(value) = value {
                globals.push((name, Value::Str(value.clone())));
            }
        }
        for (name, value) in &globals {
            speedyspec_php::set_global(name, value).map_err(|_| screen_failed())?;
        }

        // As the classic screen's request: links built from it point there, and WP::parse_request() treats it as
        // the admin's.
        let request_uri = screen_request_uri(&entry.screen_id, &pagenow, &classic);
        let php_self = screen_request_uri(&entry.screen_id, &pagenow, &BTreeMap::new());
        snapshot::set_server(&[
            ("REQUEST_METHOD", Some(Value::Str(method.into()))),
            ("REQUEST_URI", Some(Value::Str(request_uri))),
            ("PHP_SELF", Some(Value::Str(php_self))),
        ]);

        scope.query = classic;
        scope.hook_suffix = hook_suffix;
        Ok(Box::new(scope))
    }
}

/// A classic screen being rendered; dropping it puts back what entering it changed.
struct PhpScreenScope {
    /// The screen [`ScreenScope::set_screen`] makes current, its query and hook suffix.
    screen_id: String,
    query: BTreeMap<String, String>,
    hook_suffix: String,
    snapshot: Option<Snapshot>,
    die: Option<Interception>,
    /// `ob_get_level()` before the screen was entered.
    level: i64,
    /// `None`: no screen area is bound; the scope sets no screen.
    screens: Option<Rc<dyn Screens>>,
    previous: Option<ScreenInfo>,
    scripts: Option<Rc<dyn Dependencies>>,
    styles: Option<Rc<dyn Dependencies>>,
    admin_origin: Option<String>,
    exit_answer: RefCell<ExitAnswer>,
    /// What the hooks run so far printed, `(hook, html)` in order: the exit answer's parts.
    parts: RefCell<Vec<(String, String)>>,
    /// Set when a callback exited and the exit is on its way out of the script: the hook it interrupted, if any.
    exited: RefCell<Option<Option<String>>>,
}

impl PhpScreenScope {
    /// Notes that `hook` exited, when the exit is ending the script (under a native callback).
    fn note_exit(&self, hook: &str) {
        if capture::exit_pending() {
            crate::exit_answer::note_exiting();
            *self.exited.borrow_mut() = Some(Some(hook.to_owned()));
        }
    }
}

impl ScreenScope for PhpScreenScope {
    fn set_screen(&self) -> Result<(), AdminError> {
        let Some(screens) = &self.screens else {
            return Err(AdminError::Unavailable {
                area: "screen".into(),
            });
        };
        if crate::exit_answer::exiting() {
            return Err(screen_failed());
        }
        let level = capture::ob_level().ok_or_else(screen_failed)?;
        // A current_screen callback that prints would corrupt the response.
        if php("ob_start", &[]).is_err() {
            return Err(screen_failed());
        }
        let entered = screens.set_current(&self.screen_id, &self.query, &self.hook_suffix);
        capture::unwind_to(level);
        let Err(why) = entered else {
            return Ok(());
        };
        if capture::exit_pending() {
            // A current_screen callback exited: the shutdown function answers with the failure.
            crate::exit_answer::note_exiting();
            *self.exited.borrow_mut() = Some(None);
            *self.exit_answer.borrow_mut() = Rc::new(|_| {
                (
                    500,
                    Neutral::map([
                        ("code", Neutral::String("ss_admin_screen_failed".into())),
                        (
                            "message",
                            Neutral::String("A current_screen callback failed.".into()),
                        ),
                        ("data", Neutral::map([("status", Neutral::Int(500))])),
                    ]),
                )
            });
            return Err(screen_failed());
        }
        let mut label = b"A current_screen callback for ".to_vec();
        label.extend_from_slice(self.screen_id.as_bytes());
        capture::log_failure(
            &label,
            &speedyspec_php::CallFailure {
                error: speedyspec_php::PhpError::Conversion(why),
                exception: None,
            },
        );
        Err(screen_failed())
    }

    fn capture_action_stopping(
        &self,
        hook: &str,
        args: &[Neutral],
    ) -> (Vec<CapturedOutput>, Option<Interrupted>) {
        if crate::exit_answer::exiting() {
            return (Vec::new(), Some(Interrupted::Exited));
        }
        let args: Vec<Value> = args.iter().map(to_php).collect();
        let captured = capture::capture_action(hook, &args, &[], true);
        if captured.ending {
            self.note_exit(hook);
        }
        let html: String = captured
            .outputs
            .iter()
            .filter(|c| !c.error)
            .map(|c| c.html.as_str())
            .collect();
        self.parts.borrow_mut().push((hook.to_owned(), html));
        (captured.outputs, captured.stopped)
    }

    fn do_action(&self, hook: &str, args: &[Neutral]) -> Result<String, Interrupted> {
        if crate::exit_answer::exiting() {
            return Err(Interrupted::Exited);
        }
        let mut all = vec![Value::Str(hook.to_owned())];
        all.extend(args.iter().map(to_php));
        let mut label = b"The action ".to_vec();
        label.extend_from_slice(hook.as_bytes());
        let ran = capture::buffered(&label, || {
            speedyspec_php::call_catching(&Value::Str("do_action".into()), &all)
        });
        match &ran {
            Ok(html) => self
                .parts
                .borrow_mut()
                .push((hook.to_owned(), html.clone())),
            Err(Interrupted::Exited) => self.note_exit(hook),
            Err(_) => {}
        }
        ran
    }

    fn capture_action(&self, hook: &str, args: &[Neutral], skip: &[&str]) -> Vec<CapturedOutput> {
        if crate::exit_answer::exiting() {
            return Vec::new();
        }
        let args: Vec<Value> = args.iter().map(to_php).collect();
        let capture = capture::capture_action(hook, &args, skip, false);
        let captured = capture.outputs;
        if capture.ending {
            self.note_exit(hook);
        }
        let html: String = captured
            .iter()
            .filter(|c| !c.error)
            .map(|c| c.html.as_str())
            .collect();
        self.parts.borrow_mut().push((hook.to_owned(), html));
        captured
    }

    fn capture_assets(&self, run: &mut dyn FnMut()) -> CapturedAssets {
        assets::capture(
            self.scripts.as_ref(),
            self.styles.as_ref(),
            self.admin_origin.as_deref(),
            run,
        )
    }

    fn call_page(&self, hook_suffix: &str) -> Result<String, Interrupted> {
        self.do_action(hook_suffix, &[])
    }

    fn exited(&self) -> bool {
        crate::exit_answer::exiting()
    }
}

impl Drop for PhpScreenScope {
    fn drop(&mut self) {
        // A Settings API callback the settings screens rendered under this scope exited: the scope's answer, with no
        // hook part. Any other exit noted while the scope was open (an extension's bulk handler) keeps its own answer.
        let exited = self
            .exited
            .borrow_mut()
            .take()
            .or_else(|| crate::exit_answer::take_section_exit().then_some(None));
        if let Some(hook) = exited {
            // PHP refuses to run while the exit unwinds: the shutdown function answers, then the request ends and
            // takes its globals with it.
            // The route's own answer, when the route running the screen set one.
            let answer = crate::exit_answer::screen_answer()
                .unwrap_or_else(|| self.exit_answer.borrow().clone());
            crate::exit_answer::latch(Latched {
                level: self.level,
                hook,
                parts: self.parts.take(),
                answer,
            });
        }
        if crate::exit_answer::exiting() {
            // The script is ending and takes its globals with it: PHP is not called into again.
            self.die.take();
            return;
        }
        // As the reference's restore: the die handlers first, then the buffers, the screen, and last the globals and
        // superglobals, so that the snapshot's `$current_screen`, `$typenow` and `$taxnow` win over whatever
        // restoring the screen sets.
        self.die.take();
        capture::unwind_to(self.level);
        if let Some(screens) = &self.screens {
            screens.restore(self.previous.take());
        }
        if let Some(snapshot) = self.snapshot.take() {
            snapshot.restore();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post_of(fields: &[(&str, &str)]) -> Vec<(Key, Value)> {
        let mut post = Vec::new();
        for (name, value) in fields {
            register_variable(&mut post, name.as_bytes(), Value::Str((*value).into()));
        }
        post
    }

    fn s(text: &str) -> Value {
        Value::Str(text.into())
    }

    #[test]
    fn fields_register_as_php_does() {
        assert_eq!(
            post_of(&[("a.b c", "1"), (" x", "2"), ("5", "3")]),
            vec![
                (Key::Str("a_b_c".into()), s("1")),
                (Key::Str("x".into()), s("2")),
                (Key::Int(5), s("3")),
            ]
        );
        assert_eq!(
            post_of(&[("l[]", "a"), ("l[]", "b"), ("m[k][j]", "c"), ("o[p", "d")]),
            vec![
                (
                    Key::Str("l".into()),
                    Value::Array(vec![(Key::Int(0), s("a")), (Key::Int(1), s("b"))])
                ),
                (
                    Key::Str("m".into()),
                    Value::Array(vec![(
                        Key::Str("k".into()),
                        Value::Array(vec![(Key::Str("j".into()), s("c"))])
                    )])
                ),
                (Key::Str("o_p".into()), s("d")),
            ]
        );
    }

    #[test]
    fn slashes_round_trip_bytes() {
        let raw = b"O'Brien \"q\" \\ \0 \xff";
        assert_eq!(
            add_slashes(raw),
            b"O\\'Brien \\\"q\\\" \\\\ \\0 \xff".to_vec()
        );
        assert_eq!(strip_slashes(&add_slashes(raw)), raw.to_vec());
    }

    #[test]
    fn query_encoded_as_build_query() {
        let query = BTreeMap::from([
            ("page".to_owned(), "a b/c".to_owned()),
            ("x".to_owned(), "é".to_owned()),
        ]);
        assert_eq!(build_query(&query), "page=a+b%2Fc&x=%C3%A9");
        let nested = BTreeMap::from([
            ("n[0]".to_owned(), "1".to_owned()),
            ("w[x]".to_owned(), "0".to_owned()),
        ]);
        assert_eq!(build_query(&nested), "n%5B0%5D=1&w%5Bx%5D=0");
    }

    #[test]
    fn bracketed_keys_nested_in_get() {
        let query = BTreeMap::from([
            ("a".to_owned(), "b".to_owned()),
            ("n[0]".to_owned(), "1".to_owned()),
            ("n[1]".to_owned(), "2".to_owned()),
            ("w[x][y]".to_owned(), "0".to_owned()),
            ("[z]".to_owned(), "kept".to_owned()),
            ("open[".to_owned(), "kept".to_owned()),
        ]);
        let got = query_array(&query);
        let s = |v: &str| Value::Str(v.to_owned());
        assert_eq!(get(&got, &Key::Str("a".into())), Some(&s("b")));
        assert_eq!(
            get(&got, &Key::Str("n".into())),
            Some(&Value::Array(vec![
                (Key::Int(0), s("1")),
                (Key::Int(1), s("2"))
            ]))
        );
        assert_eq!(
            get(&got, &Key::Str("w".into())),
            Some(&Value::Array(vec![(
                Key::Str("x".into()),
                Value::Array(vec![(Key::Str("y".into()), s("0"))])
            )]))
        );
        assert_eq!(get(&got, &Key::Str("[z]".into())), Some(&s("kept")));
        assert_eq!(get(&got, &Key::Str("open[".into())), Some(&s("kept")));
    }
}
