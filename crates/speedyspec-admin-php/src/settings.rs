//! The settings screens' PHP edge: [`PhpSettingsHelpers`] (the WordPress helpers the settings screens call that have
//! no Rust port yet, `SettingsHelpers` over PHP), the legacy bridge's settings half (`fill_post`), and
//! [`AdminArea::settings_ports`]'s constructor, which resolves each area port from the container (`None` where nothing
//! is bound: the screens then call nothing for it and list it as unavailable).
//!
//! Every helper that runs plugin code (a filter, an action, a `wp_die()`) keeps its failure in the shell's helpers, the
//! one instance the settings ports' `ShellPorts::helpers` answers `take_failure()` from: the screens check it right
//! after each such helper (`helpers_ok`) and answer a die as the shell answers it. While the script is ending (plugin
//! code called `exit`), no helper calls into PHP.
//!
//! Patterns: Adapter ([`PhpSettingsHelpers`] behind `SettingsHelpers`); Decorator ([`ExitAwareSections`] notes an
//! `exit` in a section's or field's callback, [`GuardedPrivacyPolicy`] keeps a die in the policy text's filter,
//! [`GuardedOptions`] one in a save's option writes);
//! Memento (the guards `fill_post`, `preview_timezone`, `force_show_avatars` and `print_on_action` return put back what
//! they changed when they drop, on every path); Service Locator, optional (the area ports).

use std::cell::RefCell;
use std::rc::Rc;

use speedyspec_admin::Restore;
use speedyspec_admin_settings::{
    ActionPrinter, SettingsHelpers, SettingsPorts, TagAttributes, TimezoneChoice,
    TimezoneTransition,
};
use speedyspec_admin_shell::{ShellFailure, ShellPorts};
use speedyspec_hooks::{Key, Value as Php};
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, HookApi, HookError, HookName, HookValue,
};
use speedyspec_wp_privacy_contracts::PrivacyPolicy;
use speedyspec_wp_settings_contracts::{
    AllowedOptions, RenderedPart, SettingsField, SettingsSection, SettingsSections,
};

use crate::classic::capture::exit_pending;
use crate::exit_answer::{exiting, note_section_exit};
use crate::php_array::{get, key_of_str, push, renumber, set};
use crate::shell::PhpShellHelpers;
use crate::wp::{php_int, text_of, truthy};
use crate::{AdminArea, GuardedAllowedOptions, GuardedOptions};

/// The id of the `pre_option_timezone_string` callback the preview adds.
const PREVIEW_TIMEZONE_STRING: &str = "_ss_admin_settings_preview_timezone_string";

/// The id of the `pre_option_gmt_offset` callback the preview adds.
const PREVIEW_GMT_OFFSET: &str = "_ss_admin_settings_preview_gmt_offset";

/// The keys the legacy bridge sets itself (`settings_fields()` and `wp_referer_field()`), never taken from the values.
const BRIDGE_KEYS: [&str; 3] = ["option_page", "action", "_wp_http_referer"];

/// `DateTimeZone::ALL_WITH_BC`.
const ALL_WITH_BC: i64 = 4095;

/// The WordPress helpers the settings screens call, in PHP. A helper whose plugin code throws or dies answers empty (or
/// false, or `None`) and keeps the first failure in `shell`, for `ShellHelpers::take_failure`.
pub struct PhpSettingsHelpers {
    shell: Rc<PhpShellHelpers>,
    hooks: Rc<dyn HookApi>,
}

impl PhpSettingsHelpers {
    /// The helpers, their failures kept by `shell` (the settings ports' `ShellPorts::helpers`), adding their callbacks
    /// through `hooks` (the Hook API PHP's `add_filter()` uses).
    pub fn new(shell: Rc<PhpShellHelpers>, hooks: Rc<dyn HookApi>) -> Self {
        PhpSettingsHelpers { shell, hooks }
    }

    /// `name( args… )`, guarded: `None` when it failed (the failure kept) or the script is ending.
    fn run(&self, name: &str, args: &[Php]) -> Option<Php> {
        if exiting() {
            return None;
        }
        self.shell.run(name, args)
    }

    fn text(&self, name: &str, args: &[Php]) -> String {
        self.run(name, args)
            .map(|v| text_of(&v))
            .unwrap_or_default()
    }

    fn yes(&self, name: &str, args: &[Php]) -> bool {
        self.run(name, args).is_some_and(|v| truthy(&v))
    }

    /// `( static function ( …$params ) { body } )( …args )`, guarded as [`Self::run`] is: for the helpers that read
    /// an object or catch an exception, which no single function call can.
    fn closure(&self, what: &str, params: &str, body: &str, args: &[Php]) -> Option<Php> {
        if exiting() {
            return None;
        }
        let code = format!("return static function ( {params} ) {{ {body} }};");
        let closure = match speedyspec_php::eval("speedyspec://admin/settings", &code) {
            Ok(closure) => closure,
            Err(err) => {
                self.shell.keep_failure(crate::shell::thrown(format!(
                    "{what}: compiling the helper failed: {err}"
                )));
                return None;
            }
        };
        let (result, failure) = crate::shell::intercepted(what, || {
            speedyspec_php::call_catching(&closure, args).map_err(|f| f.error)
        });
        if let Some(failure) = failure {
            self.shell.keep_failure(failure);
        }
        result.ok()
    }

    /// Adds `callback` to `hook` at `priority`, accepting `accepted` arguments; whether it was added (a hook name PHP
    /// refuses is logged).
    fn add(&self, hook: &str, callback: Callback, priority: i64, accepted: i64) -> bool {
        match self.hooks.add_filter(
            &HookName::from(hook),
            callback,
            &Php::Int(priority),
            accepted,
        ) {
            Ok(_) => true,
            Err(err) => {
                crate::wp::error_log(&format!(
                    "speedyspec admin settings: add_filter( '{hook}' ) failed: {err}"
                ));
                false
            }
        }
    }
}

fn s(text: &str) -> Php {
    Php::Str(text.to_owned())
}

/// `$items[ $name ]`, or `null`.
fn entry(items: &Php, name: &str) -> Php {
    match &*items.read() {
        Php::Array(items) => get(items, &key_of_str(name)).cloned().unwrap_or(Php::Null),
        _ => Php::Null,
    }
}

/// The values of a PHP array, in order (nothing for anything else).
fn values(value: &Php) -> Vec<Php> {
    match &*value.read() {
        Php::Array(items) => items.iter().map(|(_, v)| v.clone()).collect(),
        _ => Vec::new(),
    }
}

/// A list of strings, as `array_map( 'strval', … )` would give it.
fn strings(value: Option<Php>) -> Vec<String> {
    value
        .map(|v| values(&v).iter().map(text_of).collect())
        .unwrap_or_default()
}

/// The failure a hook callback reports for a failed PHP call: it carries the thrown object, which the Hook API's PHP
/// bridge rethrows unchanged.
fn hook_failure(failure: speedyspec_php::CallFailure) -> HookError {
    let message = match &failure.error {
        speedyspec_php::PhpError::Exception { message, .. } => message.clone(),
        other => other.to_string(),
    };
    HookError {
        message,
        payload: failure
            .exception
            .map(|exception| Rc::new(exception) as Rc<dyn std::any::Any>),
    }
}

impl SettingsHelpers for PhpSettingsHelpers {
    fn get_site_option(&self, name: &str) -> HookValue {
        self.run("get_site_option", &[s(name)])
            .unwrap_or(Php::Bool(false))
    }

    fn is_utf8_charset(&self) -> bool {
        self.yes("is_utf8_charset", &[])
    }

    fn get_locale(&self) -> String {
        self.text("get_locale", &[])
    }

    fn date_i18n(&self, format: &str, gmt: bool) -> String {
        self.text("date_i18n", &[s(format), Php::Bool(false), Php::Bool(gmt)])
    }

    fn wp_date(&self, format: &str, timestamp: Option<i64>) -> String {
        let timestamp = timestamp.map_or(Php::Null, Php::Int);
        self.text("wp_date", &[s(format), timestamp])
    }

    fn html_tag_attributes(&self, html: &str, tag: &str) -> Vec<TagAttributes> {
        const BODY: &str = "$processor = new WP_HTML_Tag_Processor( $html ); $tags = array(); \
            while ( $processor->next_tag( $tag ) ) { $attributes = array(); \
            foreach ( (array) $processor->get_attribute_names_with_prefix( '' ) as $name ) { \
            $value = $processor->get_attribute( $name ); \
            $attributes[] = array( (string) $name, true === $value ? null : (string) $value ); } \
            $tags[] = $attributes; } return $tags;";
        let found = self.closure(
            "WP_HTML_Tag_Processor",
            "$html, $tag",
            BODY,
            &[s(html), s(tag)],
        );
        found
            .map(|tags| {
                values(&tags)
                    .iter()
                    .map(|attributes| {
                        values(attributes)
                            .iter()
                            .map(|pair| {
                                let name = text_of(&entry_at(pair, 0));
                                let value = match entry_at(pair, 1) {
                                    Php::Null => None,
                                    value => Some(text_of(&value)),
                                };
                                (name, value)
                            })
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn timezone_identifiers_list(&self) -> Vec<String> {
        strings(self.run("timezone_identifiers_list", &[Php::Int(ALL_WITH_BC)]))
    }

    fn esc_attr(&self, text: &str) -> String {
        self.text("esc_attr", &[s(text)])
    }

    /// PHP's `sprintf()`. A format that asks for more arguments than given throws `ArgumentCountError` (a bad format a
    /// `ValueError`), uncaught in the reference: a fatal error, so it is kept as a failure (`Thrown`, logged) that the
    /// caller's `take_failure()` answers as WordPress's fatal error; the text is then empty.
    fn sprintf(&self, format: &str, args: &[&str]) -> String {
        let mut all = vec![s(format)];
        all.extend(args.iter().map(|arg| s(arg)));
        self.text("sprintf", &all)
    }

    fn error_log(&self, message: &str) {
        if !exiting() {
            crate::wp::error_log(message);
        }
    }

    fn translate_with_context(&self, text: &str, context: &str) -> String {
        self.text("_x", &[s(text), s(context)])
    }

    fn translate_plural(&self, single: &str, plural: &str, number: i64) -> String {
        self.text("_n", &[s(single), s(plural), Php::Int(number)])
    }

    fn weekday(&self, day: i64) -> String {
        self.closure(
            "$wp_locale->get_weekday()",
            "$day",
            "global $wp_locale; return $wp_locale->get_weekday( $day );",
            &[Php::Int(day)],
        )
        .map(|v| text_of(&v))
        .unwrap_or_default()
    }

    fn translate_user_role(&self, name: &str) -> String {
        self.text("translate_user_role", &[s(name)])
    }

    fn timezone_choices(&self) -> Vec<TimezoneChoice> {
        let Some(locale) = self.run("get_user_locale", &[]) else {
            return Vec::new();
        };
        let Some(groups) = self.run("wp_get_timezone_choices", &[locale]) else {
            return Vec::new();
        };
        values(&groups)
            .iter()
            .map(|group| TimezoneChoice {
                group: text_of(&entry(group, "group")),
                options: values(&entry(group, "options"))
                    .iter()
                    .map(|option| {
                        (
                            text_of(&entry(option, "value")),
                            text_of(&entry(option, "label")),
                        )
                    })
                    .collect(),
            })
            .collect()
    }

    fn canonical_timezone_identifiers(&self) -> Vec<String> {
        strings(self.run("timezone_identifiers_list", &[]))
    }

    fn timezone_in_dst(&self, zone: &str) -> Option<bool> {
        const BODY: &str = "try { $now = new DateTime( 'now', new DateTimeZone( $zone ) ); } \
            catch ( Exception $e ) { return null; } return (bool) $now->format( 'I' );";
        match self.closure("new DateTimeZone()", "$zone", BODY, &[s(zone)])? {
            Php::Bool(dst) => Some(dst),
            _ => None,
        }
    }

    fn next_timezone_transition(&self, zone: &str) -> Option<TimezoneTransition> {
        const BODY: &str = "$timezone = @timezone_open( $zone ); if ( false === $timezone ) { return null; } \
            $transitions = timezone_transitions_get( $timezone, time() ); \
            if ( empty( $transitions[1] ) ) { return null; } \
            return array( (int) $transitions[1]['ts'], (bool) $transitions[1]['isdst'] );";
        let transition = self.closure("timezone_transitions_get()", "$zone", BODY, &[s(zone)])?;
        if !matches!(&*transition.read(), Php::Array(_)) {
            return None;
        }
        Some(TimezoneTransition {
            timestamp: php_int(&entry_at(&transition, 0)),
            is_dst: truthy(&entry_at(&transition, 1)),
        })
    }

    fn sanitize_option(&self, name: &str, value: HookValue) -> HookValue {
        self.run("sanitize_option", &[s(name), value])
            .unwrap_or(Php::Null)
    }

    fn constant(&self, name: &str) -> Option<HookValue> {
        if exiting() || !self.yes("defined", &[s(name)]) {
            return None;
        }
        self.run("constant", &[s(name)])
    }

    fn preview_timezone(&self, timezone_string: &str, gmt_offset: HookValue) -> Box<dyn Restore> {
        let zone = timezone_string.to_owned();
        let string = move |_: &[HookValue]| -> Result<HookValue, HookError> { Ok(s(&zone)) };
        let named = !timezone_string.is_empty();
        let offset = move |_: &[HookValue]| -> Result<HookValue, HookError> {
            if !named {
                return Ok(gmt_offset.clone());
            }
            speedyspec_php::call_catching(&s("wp_timezone_override_offset"), &[])
                .map_err(hook_failure)
        };
        let mut added = Vec::new();
        for (hook, id, callback) in [
            (
                "pre_option_timezone_string",
                PREVIEW_TIMEZONE_STRING,
                Callback::rust(PREVIEW_TIMEZONE_STRING, string),
            ),
            (
                "pre_option_gmt_offset",
                PREVIEW_GMT_OFFSET,
                Callback::rust(PREVIEW_GMT_OFFSET, offset),
            ),
        ] {
            if self.add(hook, callback, i64::MAX, 1) {
                added.push((hook, id, i64::MAX));
            }
        }
        Box::new(Removed {
            hooks: self.hooks.clone(),
            added,
        })
    }

    fn wp_sprintf(&self, format: &str, args: &[HookValue]) -> String {
        let mut all = vec![s(format)];
        all.extend(args.iter().cloned());
        self.text("wp_sprintf", &all)
    }

    fn wp_generate_password(&self, length: u32, special_chars: bool) -> String {
        self.text(
            "wp_generate_password",
            &[Php::Int(i64::from(length)), Php::Bool(special_chars)],
        )
    }

    fn connectors_mask_api_key(&self, key: &str) -> String {
        mask_api_key(key)
    }

    fn fill_post(&self, values: &[(String, HookValue)], option_page: &str) -> Box<dyn Restore> {
        if exiting() {
            return Box::new(Unchanged);
        }
        let kept = PostMemento {
            post: speedyspec_php::global("_POST"),
            request: speedyspec_php::global("_REQUEST"),
        };
        // What `settings_fields()` posts first: the option page, the action and (`wp_referer_field()`) the referring
        // page, when the request names one. No nonce: none was made for this request.
        let mut post = Vec::new();
        set(&mut post, key_of_str("option_page"), s(option_page));
        set(&mut post, key_of_str("action"), s("update"));
        if let Some(referer) = request_referer() {
            set(&mut post, key_of_str("_wp_http_referer"), s(&referer));
        }
        for (name, value) in values {
            if !BRIDGE_KEYS.contains(&name.as_str()) {
                set(&mut post, key_of_str(name), value.clone());
            }
        }
        let post = crate::classic::wp_slash(&Php::Array(post));
        // `array_merge( $_GET, $_POST )`, as `wp_magic_quotes()` builds it: the query's integer keys renumbered, a posted
        // string key replacing the query's in its place, a posted integer key appended.
        let query = match speedyspec_php::global("_GET").map(|get| get.read().into_owned()) {
            Some(Php::Array(items)) => items,
            _ => Vec::new(),
        };
        let mut request = renumber(query);
        if let Php::Array(posted) = &post {
            for (key, value) in posted {
                match key {
                    Key::Int(_) => push(&mut request, value.clone()),
                    Key::Str(_) => set(&mut request, key.clone(), value.clone()),
                }
            }
        }
        let _ = speedyspec_php::set_global("_POST", &post);
        let _ = speedyspec_php::set_global("_REQUEST", &Php::Array(request));
        Box::new(kept)
    }

    fn post_row_status(&self, id: u64) -> Option<String> {
        let status = self.closure(
            "get_post()",
            "$id",
            "$post = get_post( $id ); return $post ? (string) $post->post_status : null;",
            &[Php::Int(id as i64)],
        )?;
        match status {
            Php::Null => None,
            status => Some(text_of(&status)),
        }
    }

    fn get_post_status(&self, id: u64) -> Option<String> {
        match self.run("get_post_status", &[Php::Int(id as i64)])? {
            Php::Bool(false) => None,
            status => Some(text_of(&status)),
        }
    }

    fn get_permalink(&self, id: u64) -> Option<String> {
        match self.run("get_permalink", &[Php::Int(id as i64)])? {
            Php::Bool(false) => None,
            link => Some(text_of(&link)),
        }
    }

    fn current_theme_supports(&self, feature: &str) -> bool {
        self.yes("current_theme_supports", &[s(feature)])
    }

    fn force_show_avatars(&self) -> Box<dyn Restore> {
        let always = |_: &[HookValue]| -> Result<HookValue, HookError> { Ok(Php::Bool(true)) };
        // `__return_true` by name, as the reference adds it: `remove_filter()` finds the same callback.
        let added = self.add(
            "pre_option_show_avatars",
            Callback::rust("__return_true", always),
            100,
            1,
        );
        Box::new(Removed {
            hooks: self.hooks.clone(),
            added: if added {
                vec![("pre_option_show_avatars", "__return_true", 100)]
            } else {
                Vec::new()
            },
        })
    }

    fn print_on_action(
        &self,
        hook: &str,
        callback: &'static str,
        print: ActionPrinter,
    ) -> Box<dyn Restore> {
        let printer = move |_: &[HookValue]| -> Result<HookValue, HookError> {
            if exiting() {
                return Ok(Php::Null);
            }
            match print() {
                Ok(html) => speedyspec_php::call_catching(&s("printf"), &[s("%s"), s(&html)])
                    .map(|_| Php::Null)
                    .map_err(hook_failure),
                // Failing as the printer's plugin code failed: a die dies again (the interception that saw it
                // answers it), anything else is thrown.
                Err(ShellFailure::Died { message, status }) => {
                    let args =
                        Php::Array(vec![(key_of_str("response"), Php::Int(i64::from(status)))]);
                    match speedyspec_php::call_catching(&s("wp_die"), &[s(&message), s(""), args]) {
                        Err(failure) => Err(hook_failure(failure)),
                        Ok(_) => Err(HookError::message(message)),
                    }
                }
                Err(ShellFailure::Thrown { detail }) => Err(HookError::message(detail)),
            }
        };
        let hook = hook.to_owned();
        let added = self.add(&hook, Callback::rust(callback, printer), 10, 1);
        Box::new(RemovedOwned {
            hooks: self.hooks.clone(),
            hook,
            callback,
            added,
        })
    }
}

/// The request's referer as `wp_referer_field()` would have posted it from that page: its path and query
/// (`$_SERVER['REQUEST_URI']` there), without the fragment; `None` when the request names no referer.
fn request_referer() -> Option<String> {
    let server = match speedyspec_php::global("_SERVER").map(|server| server.read().into_owned()) {
        Some(Php::Array(items)) => items,
        _ => return None,
    };
    let referer = match get(&server, &key_of_str("HTTP_REFERER")) {
        Some(Php::Str(referer)) if !referer.is_empty() => referer.clone(),
        _ => return None,
    };
    Some(request_uri(&referer))
}

/// The path and query of `url` (`/` when it has no path), without its fragment; a URL without a scheme as it is.
fn request_uri(url: &str) -> String {
    let url = url.split('#').next().unwrap_or_default();
    let Some((_, rest)) = url.split_once("://") else {
        return url.to_owned();
    };
    match rest.find(['/', '?']) {
        Some(at) if rest[at..].starts_with('/') => rest[at..].to_owned(),
        Some(at) => format!("/{}", &rest[at..]),
        None => "/".to_owned(),
    }
}

/// `$value[ $at ]` of a list, or `null`.
fn entry_at(value: &Php, at: i64) -> Php {
    match &*value.read() {
        Php::Array(items) => get(items, &Key::Int(at)).cloned().unwrap_or(Php::Null),
        _ => Php::Null,
    }
}

/// `_wp_connectors_mask_api_key( $key )`: a key of four bytes or fewer as it is, else a bullet for each byte but the
/// last four (at most 16) and those four, byte for byte as PHP's `strlen()` and `substr()` count.
pub(crate) fn mask_api_key(key: &str) -> String {
    let bytes = key.as_bytes();
    if bytes.len() <= 4 {
        return key.to_owned();
    }
    let mut masked = "\u{2022}".repeat((bytes.len() - 4).min(16)).into_bytes();
    masked.extend_from_slice(&bytes[bytes.len() - 4..]);
    String::from_utf8_lossy(&masked).into_owned()
}

/// Nothing to put back (the script was ending, so nothing was changed).
struct Unchanged;

impl Restore for Unchanged {}

/// `$_POST` and `$_REQUEST` as they were before the bridge filled them: put back when dropped, on every path, unless
/// the script is ending (it takes them with it).
struct PostMemento {
    post: Option<Php>,
    request: Option<Php>,
}

impl Drop for PostMemento {
    fn drop(&mut self) {
        if exiting() {
            return;
        }
        for (name, value) in [("_POST", &self.post), ("_REQUEST", &self.request)] {
            let _ =
                speedyspec_php::set_global(name, value.as_ref().unwrap_or(&Php::Array(Vec::new())));
        }
    }
}

impl Restore for PostMemento {}

/// Callbacks added through the Hook API: removed when dropped, on every path (the Hook API is Rust, so even an
/// ending script lets them go).
struct Removed {
    hooks: Rc<dyn HookApi>,
    added: Vec<(&'static str, &'static str, i64)>,
}

impl Drop for Removed {
    fn drop(&mut self) {
        for (hook, id, priority) in &self.added {
            let _ = self.hooks.remove_filter(
                &HookName::from(*hook),
                CallbackId(Some((*id).to_owned())),
                &Php::Int(*priority),
            );
        }
    }
}

impl Restore for Removed {}

/// The action callback [`SettingsHelpers::print_on_action`] added: removed when dropped.
struct RemovedOwned {
    hooks: Rc<dyn HookApi>,
    hook: String,
    callback: &'static str,
    added: bool,
}

impl Drop for RemovedOwned {
    fn drop(&mut self) {
        if self.added {
            let _ = self.hooks.remove_filter(
                &HookName::from(self.hook.as_str()),
                CallbackId(Some(self.callback.to_owned())),
                &Php::Int(10),
            );
        }
    }
}

impl Restore for RemovedOwned {}

/// The sections and fields, a callback's `exit` noted (Decorator): under a classic screen, an `exit` in a section's or
/// field's callback is on its way out of the script, so the script is marked as ending (the screen then stops, and the
/// shutdown function answers); while it is ending, no callback runs and nothing is read.
pub struct ExitAwareSections {
    pub inner: Rc<dyn SettingsSections>,
}

impl ExitAwareSections {
    fn rendered(&self, render: impl FnOnce() -> RenderedPart) -> RenderedPart {
        if exiting() {
            return RenderedPart {
                html: String::new(),
                error: true,
            };
        }
        let part = render();
        if part.error && exit_pending() {
            note_section_exit();
        }
        part
    }
}

impl SettingsSections for ExitAwareSections {
    fn sections(&self, page: &str) -> Vec<SettingsSection> {
        if exiting() {
            return Vec::new();
        }
        self.inner.sections(page)
    }

    fn fields(&self, page: &str, section: &str) -> Vec<SettingsField> {
        if exiting() {
            return Vec::new();
        }
        self.inner.fields(page, section)
    }

    fn render_section(&self, page: &str, section: &str) -> RenderedPart {
        self.rendered(|| self.inner.render_section(page, section))
    }

    fn render_field(&self, page: &str, section: &str, field: &str) -> RenderedPart {
        self.rendered(|| self.inner.render_field(page, section, field))
    }
}

/// The privacy policy's suggested text, its `wp_get_default_privacy_policy_content` filter guarded (Decorator): a die
/// or an exception there is kept for `take_failure()`, and the text is then empty.
pub struct GuardedPrivacyPolicy {
    pub inner: Rc<dyn PrivacyPolicy>,
    pub helpers: Rc<PhpShellHelpers>,
}

impl PrivacyPolicy for GuardedPrivacyPolicy {
    fn default_content(&self) -> String {
        self.helpers
            .guard_port(
                "wp_get_default_privacy_policy_content()",
                || (),
                || Ok::<_, ()>(self.inner.default_content()),
            )
            .unwrap_or_default()
    }
}

/// The settings ports for one request (see [`AdminArea::settings_ports`]).
pub(crate) fn settings_ports(
    area: &AdminArea,
    mut shell: ShellPorts,
    hooks: Rc<dyn HookApi>,
) -> SettingsPorts {
    use speedyspec_wp_i18n_contracts::AvailableTranslations;
    use speedyspec_wp_i18n_contracts::keys::AVAILABLE_TRANSLATIONS;
    use speedyspec_wp_media_contracts::SITE_ICONS;
    use speedyspec_wp_media_contracts::SiteIcons;
    use speedyspec_wp_posts_contracts::{PAGE_CHOICES, POST_FORMATS, POST_WRITES};
    use speedyspec_wp_posts_contracts::{PageChoices, PostFormats, PostWrites};
    use speedyspec_wp_privacy_contracts::keys::PRIVACY_POLICY;
    use speedyspec_wp_settings_contracts::OptionRows;
    use speedyspec_wp_settings_contracts::keys::{ALLOWED_OPTIONS, OPTION_ROWS, SETTINGS_SECTIONS};
    use speedyspec_wp_taxonomy_contracts::TERM_CHOICES;
    use speedyspec_wp_taxonomy_contracts::TermChoices;
    use speedyspec_wp_users_contracts::{AVATARS, LOCALES, USER_WRITES};
    use speedyspec_wp_users_contracts::{Avatars, Locales, UserWrites};

    let container = &area.state.container;
    macro_rules! port {
        ($t:ty, $key:expr) => {
            speedyspec_admin::optional_port::<$t>(container, $key)
                .ok()
                .flatten()
        };
    }
    // One helpers instance for the shell's ports and the settings helpers, so `take_failure()` sees a failure either
    // meets: the shell's own helpers are replaced, and the shell's guarded allowed options guarded by them.
    let helpers = Rc::new(
        PhpShellHelpers::new(area.state.hosting.borrow().clone())
            .with_classic_admin(area.classic_admin())
            .with_dependencies(shell.scripts.clone(), shell.styles.clone()),
    );
    shell.helpers = helpers.clone();
    // The save's writes run plugin hooks: a die there is answered as the shell answers it.
    shell.options = Rc::new(GuardedOptions {
        inner: shell.options.clone(),
        helpers: helpers.clone(),
    });
    shell.settings_allowed = port!(dyn AllowedOptions, ALLOWED_OPTIONS).map(|inner| {
        Rc::new(GuardedAllowedOptions {
            inner,
            helpers: helpers.clone(),
        }) as Rc<dyn AllowedOptions>
    });
    let sections = port!(dyn SettingsSections, SETTINGS_SECTIONS)
        .map(|inner| Rc::new(ExitAwareSections { inner }) as Rc<dyn SettingsSections>);
    let privacy = port!(dyn PrivacyPolicy, PRIVACY_POLICY).map(|inner| {
        Rc::new(GuardedPrivacyPolicy {
            inner,
            helpers: helpers.clone(),
        }) as Rc<dyn PrivacyPolicy>
    });
    SettingsPorts {
        helpers: Rc::new(PhpSettingsHelpers::new(helpers, hooks)),
        // The guarded port: a dying `allowed_options` filter is answered as the shell answers it.
        allowed: shell.settings_allowed.clone(),
        errors: shell.settings_errors.clone(),
        sections,
        rows: port!(dyn OptionRows, OPTION_ROWS),
        terms: port!(dyn TermChoices, TERM_CHOICES),
        pages: port!(dyn PageChoices, PAGE_CHOICES),
        formats: port!(dyn PostFormats, POST_FORMATS),
        site_icons: port!(dyn SiteIcons, SITE_ICONS),
        avatars: port!(dyn Avatars, AVATARS),
        user_writes: port!(dyn UserWrites, USER_WRITES),
        locales: port!(dyn Locales, LOCALES),
        translations: port!(dyn AvailableTranslations, AVAILABLE_TRANSLATIONS),
        post_writes: port!(dyn PostWrites, POST_WRITES),
        privacy,
        // A fresh collector for each call: what one save skipped is never another's.
        skipped: Rc::new(RefCell::new(Vec::new())),
        shell,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn referer_as_its_request_uri() {
        assert_eq!(
            request_uri("https://a.example/wp-admin/options.php?x=1#top"),
            "/wp-admin/options.php?x=1"
        );
        assert_eq!(request_uri("https://a.example"), "/");
        assert_eq!(request_uri("https://a.example?x=1"), "/?x=1");
        assert_eq!(request_uri("/relative?x"), "/relative?x");
    }

    #[test]
    fn masks_all_but_the_last_four_bytes() {
        assert_eq!(mask_api_key(""), "");
        assert_eq!(mask_api_key("abcd"), "abcd");
        assert_eq!(mask_api_key("abcde"), "\u{2022}bcde");
        assert_eq!(
            mask_api_key(&"k".repeat(40)),
            "\u{2022}".repeat(16) + "kkkk"
        );
    }
}
