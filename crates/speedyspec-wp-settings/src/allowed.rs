//! The allowed options: `wp_get_allowed_options()`, `_wp_admin_classic_allowed_options()`, the `rest_api_init`
//! recorders and `option_update_filter()` / `add_allowed_options()`, with PHP's array semantics over hook values.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use speedyspec_wp_hooks_contracts::{Callback, HookApi, HookError, HookName, HookValue, Key};
use speedyspec_wp_settings_contracts::{AllowedGroups, AllowedOptions, SettingsApiError};

use crate::SettingsState;

/// The id (function name) of the `allowed_options` callback that merges the registered groups.
pub const OPTION_UPDATE_FILTER: &str = "option_update_filter";
/// The id of the `rest_api_init` callback (priority `PHP_INT_MIN`) that starts recording the REST registrations.
pub const REST_ALLOWED_OPTIONS_START: &str = "_wp_admin_rest_allowed_options_start";
/// The id of the `rest_api_init` callback (priority `PHP_INT_MAX`) that stops recording them.
pub const REST_ALLOWED_OPTIONS_END: &str = "_wp_admin_rest_allowed_options_end";
/// The message of the deprecated `whitelist_options` filter, before translation.
pub const WHITELIST_MESSAGE: &str = "Please consider writing more inclusive code.";

/// The site facts and options the list depends on (WordPress's helpers, reached through PHP).
pub trait AllowedOptionsSite {
    /// `is_multisite()`.
    fn multisite(&self) -> bool;
    /// `defined( $name )`.
    fn constant_defined(&self, name: &str) -> bool;
    /// `get_option( $name )`.
    fn option(&self, name: &str) -> Result<HookValue, HookError>;
    /// `get_site_option( $name )`.
    fn site_option(&self, name: &str) -> Result<HookValue, HookError>;
    /// `is_utf8_charset()`.
    fn is_utf8_charset(&self) -> Result<bool, HookError>;
}

/// `apply_filters_deprecated( $hook, array( $value ), $since, $replacement, __( $message ) )`: the Hook API port has
/// no `apply_filters_deprecated`. The implementation translates `message` (always, as WordPress evaluates `__()`
/// before the call), gives the deprecation notice when the hook has callbacks, then applies them.
pub trait DeprecatedHook {
    fn apply(
        &self,
        hook: &str,
        value: HookValue,
        since: &str,
        replacement: &str,
        message: &str,
    ) -> Result<HookValue, HookError>;
}

/// Option group => option name => copies `rest_api_init` added (`_wp_admin_rest_allowed_options()`'s statics).
pub type RestCounts = Vec<(Key, Vec<(Key, i64)>)>;

/// What `rest_api_init` registered, recorded between its first and last callbacks. Kept for one request.
#[derive(Default)]
pub struct RestRegistrations {
    before: RefCell<Option<Vec<(Key, HookValue)>>>,
    rest_only: RefCell<RestCounts>,
}

impl RestRegistrations {
    /// `start`: `$before = (array) $new_allowed_options`.
    pub fn start(&self, registered: &HookValue) {
        *self.before.borrow_mut() = Some(cast_array(registered));
    }

    /// `end`: adds the copies of each string name registered since `start`; nothing without a `start`.
    pub fn end(&self, registered: &HookValue) {
        let Some(before) = self.before.borrow_mut().take() else {
            return;
        };
        let mut rest_only = self.rest_only.borrow_mut();
        for (group, names) in cast_array(registered) {
            let now = count_strings(&names);
            let then = match get(&before, &group) {
                Some(names) if !matches!(names, HookValue::Null) => count_strings(names),
                _ => Vec::new(),
            };
            for (name, count) in now {
                let added = count - get(&then, &name).copied().unwrap_or(0);
                if added > 0 {
                    let index = match rest_only.iter().position(|(g, _)| *g == group) {
                        Some(i) => i,
                        None => {
                            rest_only.push((group.clone(), Vec::new()));
                            rest_only.len() - 1
                        }
                    };
                    let counts = &mut rest_only[index].1;
                    match counts.iter_mut().find(|(n, _)| *n == name) {
                        Some((_, c)) => *c += added,
                        None => counts.push((name, added)),
                    }
                }
            }
        }
    }

    /// The copies recorded so far.
    pub fn counts(&self) -> RestCounts {
        self.rest_only.borrow().clone()
    }

    /// Forgets everything (a new request).
    pub fn clear(&self) {
        *self.before.borrow_mut() = None;
        self.rest_only.borrow_mut().clear();
    }
}

/// `wp_get_allowed_options()` and the classic list, over the settings state and the site.
pub struct WpAllowedOptions {
    pub state: Rc<dyn SettingsState>,
    pub hooks: Rc<dyn HookApi>,
    pub site: Rc<dyn AllowedOptionsSite>,
    pub deprecated_hook: Rc<dyn DeprecatedHook>,
    /// What `rest_api_init` registered in this request.
    pub rest: Rc<RestRegistrations>,
}

const CORE: &[(&str, &[&str])] = &[
    (
        "general",
        &[
            "blogname",
            "blogdescription",
            "site_icon",
            "gmt_offset",
            "date_format",
            "time_format",
            "start_of_week",
            "timezone_string",
            "WPLANG",
            "new_admin_email",
        ],
    ),
    (
        "discussion",
        &[
            "default_pingback_flag",
            "default_ping_status",
            "default_comment_status",
            "comments_notify",
            "moderation_notify",
            "comment_moderation",
            "require_name_email",
            "comment_previously_approved",
            "comment_max_links",
            "moderation_keys",
            "disallowed_keys",
            "show_avatars",
            "avatar_rating",
            "avatar_default",
            "close_comments_for_old_posts",
            "close_comments_days_old",
            "thread_comments",
            "thread_comments_depth",
            "page_comments",
            "comments_per_page",
            "default_comments_page",
            "comment_order",
            "comment_registration",
            "show_comments_cookies_opt_in",
            "wp_notes_notify",
        ],
    ),
    (
        "media",
        &[
            "thumbnail_size_w",
            "thumbnail_size_h",
            "thumbnail_crop",
            "medium_size_w",
            "medium_size_h",
            "large_size_w",
            "large_size_h",
            "image_default_size",
            "image_default_align",
            "image_default_link_type",
        ],
    ),
    (
        "reading",
        &[
            "posts_per_page",
            "posts_per_rss",
            "rss_use_excerpt",
            "show_on_front",
            "page_on_front",
            "page_for_posts",
            "blog_public",
        ],
    ),
    (
        "writing",
        &[
            "default_category",
            "default_email_category",
            "default_link_category",
            "default_post_format",
        ],
    ),
    ("misc", &[]),
    ("options", &[]),
    ("privacy", &[]),
];

/// The list before any condition: the reference's array literal, then `misc`, `options` and `privacy`.
fn core_list() -> Vec<(Key, HookValue)> {
    CORE.iter()
        .map(|(group, names)| {
            (
                Key::Str((*group).to_owned()),
                HookValue::Array(
                    names
                        .iter()
                        .enumerate()
                        .map(|(i, n)| (Key::Int(i as i64), HookValue::Str((*n).to_owned())))
                        .collect(),
                ),
            )
        })
        .collect()
}

/// `$allowed_options[ $group ][] = $name` for names, on the list built here (every group an array).
fn append(list: &mut [(Key, HookValue)], group: &str, names: &[&str]) {
    let key = Key::Str(group.to_owned());
    if let Some((_, HookValue::Array(items))) = list.iter_mut().find(|(k, _)| *k == key) {
        for name in names {
            push(items, HookValue::Str((*name).to_owned()));
        }
    }
}

fn hook_error(err: HookError) -> SettingsApiError {
    SettingsApiError::Hook(err.message)
}

impl WpAllowedOptions {
    /// `wp_get_allowed_options()`: the core list, the site's conditions, then the deprecated `whitelist_options` and
    /// `allowed_options` filters, as PHP gets it back (whatever the filters made of it).
    pub fn allowed_options_value(&self) -> Result<HookValue, HookError> {
        let mut list = core_list();
        let by_email = self.hooks.apply_filters(
            &HookName::from("enable_post_by_email_configuration"),
            HookValue::Bool(true),
            Vec::new(),
        )?;
        if truthy(&by_email) {
            append(
                &mut list,
                "writing",
                &[
                    "mailserver_url",
                    "mailserver_port",
                    "mailserver_login",
                    "mailserver_pass",
                ],
            );
        }
        if !self.site.is_utf8_charset()? {
            append(&mut list, "reading", &["blog_charset"]);
        }
        if less_than(&self.site.site_option("initial_db_version")?, 32453) {
            append(&mut list, "writing", &["use_smilies", "use_balanceTags"]);
        }
        if !self.site.multisite() {
            if !self.site.constant_defined("WP_SITEURL") {
                append(&mut list, "general", &["siteurl"]);
            }
            if !self.site.constant_defined("WP_HOME") {
                append(&mut list, "general", &["home"]);
            }
            append(
                &mut list,
                "general",
                &["users_can_register", "default_role"],
            );
            if identical(
                &self.site.option("blog_public")?,
                &HookValue::Str("1".into()),
            ) {
                append(&mut list, "writing", &["ping_sites"]);
            }
            append(&mut list, "media", &["uploads_use_yearmonth_folders"]);
            // `get_option( 'upload_url_path' ) || get_option( 'upload_path' ) && 'wp-content/uploads' !==
            // get_option( 'upload_path' )`: each read as often as PHP reads it.
            let unlocked = truthy(&self.site.option("upload_url_path")?)
                || (truthy(&self.site.option("upload_path")?)
                    && !identical(
                        &HookValue::Str("wp-content/uploads".into()),
                        &self.site.option("upload_path")?,
                    ));
            if unlocked {
                append(&mut list, "media", &["upload_path", "upload_url_path"]);
            }
        }
        let list = self.deprecated_hook.apply(
            "whitelist_options",
            HookValue::Array(list),
            "5.5.0",
            "allowed_options",
            WHITELIST_MESSAGE,
        )?;
        self.hooks
            .apply_filters(&HookName::from("allowed_options"), list, Vec::new())
    }

    /// `_wp_admin_classic_allowed_options()`: `wp_get_allowed_options()` with the copies of settings `rest_api_init`
    /// registered taken out of `$new_allowed_options` while it runs, then `$new_allowed_options` put back.
    pub fn classic_allowed_options_value(&self) -> Result<HookValue, HookError> {
        let saved = self.state.registered_raw();
        let mut changed = false;
        if let HookValue::Array(groups) = &saved {
            let mut groups = groups.clone();
            for (group, counts) in self.rest.counts() {
                let Some(slot) = groups.iter_mut().find(|(k, _)| *k == group).map(|(_, v)| v)
                else {
                    continue;
                };
                if matches!(slot, HookValue::Null) {
                    continue;
                }
                let mut counts = counts;
                let mut kept = Vec::new();
                for (_, name) in cast_array(slot) {
                    let counted = name_key(&name)
                        .and_then(|key| counts.iter_mut().find(|(n, c)| *n == key && *c > 0));
                    match counted {
                        Some((_, c)) => *c -= 1,
                        None => push(&mut kept, name),
                    }
                }
                *slot = HookValue::Array(kept);
            }
            self.state.set_registered_raw(HookValue::Array(groups));
            changed = true;
        }
        let result = self.allowed_options_value();
        if changed {
            self.state.set_registered_raw(saved);
        }
        result
    }

    /// `option_update_filter( $options )`: the registered groups (`$new_allowed_options`) added to `options`.
    pub fn option_update_filter(&self, options: HookValue) -> HookValue {
        let registered = self.state.registered_raw();
        if !matches!(registered, HookValue::Array(_)) {
            return options;
        }
        self.add_allowed_options(&registered, options)
    }

    /// `add_allowed_options( $new_options, $options )`: with `$options` `''`, on the global `$allowed_options`,
    /// which it changes.
    pub fn add_allowed_options(&self, new_options: &HookValue, options: HookValue) -> HookValue {
        if is_empty_string(&options) {
            let merged = add_allowed_options(new_options, self.state.allowed_global());
            self.state.set_allowed_global(merged.clone());
            return merged;
        }
        add_allowed_options(new_options, options)
    }

    /// `_wp_admin_rest_allowed_options_start()`.
    pub fn record_rest_start(&self) {
        self.rest.start(&self.state.registered_raw());
    }

    /// `_wp_admin_rest_allowed_options_end()`.
    pub fn record_rest_end(&self) {
        self.rest.end(&self.state.registered_raw());
    }

    /// Hooks the native callbacks as WordPress hooks its functions: `option_update_filter` on `allowed_options` at
    /// 10, and the recorders on `rest_api_init` at `PHP_INT_MIN` and `PHP_INT_MAX`. Each is known by its function
    /// name, so `remove_filter( 'allowed_options', 'option_update_filter' )` removes it.
    pub fn register_hooks(self: &Rc<Self>) -> Result<(), HookError> {
        let me: Weak<Self> = Rc::downgrade(self);
        let filter = move |args: &[HookValue]| -> Result<HookValue, HookError> {
            let options = args.first().cloned().unwrap_or(HookValue::Null);
            Ok(match me.upgrade() {
                Some(me) => me.option_update_filter(options),
                None => options,
            })
        };
        self.hooks.add_filter(
            &HookName::from("allowed_options"),
            Callback::rust(OPTION_UPDATE_FILTER, filter),
            &HookValue::Int(10),
            1,
        )?;
        let me: Weak<Self> = Rc::downgrade(self);
        let start = move |_: &[HookValue]| -> Result<HookValue, HookError> {
            if let Some(me) = me.upgrade() {
                me.record_rest_start();
            }
            Ok(HookValue::Null)
        };
        self.hooks.add_filter(
            &HookName::from("rest_api_init"),
            Callback::rust(REST_ALLOWED_OPTIONS_START, start),
            &HookValue::Int(i64::MIN),
            1,
        )?;
        let me: Weak<Self> = Rc::downgrade(self);
        let end = move |_: &[HookValue]| -> Result<HookValue, HookError> {
            if let Some(me) = me.upgrade() {
                me.record_rest_end();
            }
            Ok(HookValue::Null)
        };
        self.hooks.add_filter(
            &HookName::from("rest_api_init"),
            Callback::rust(REST_ALLOWED_OPTIONS_END, end),
            &HookValue::Int(i64::MAX),
            1,
        )?;
        Ok(())
    }
}

impl AllowedOptions for WpAllowedOptions {
    fn allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.allowed_options_value()
            .map(|v| groups_of(&v))
            .map_err(hook_error)
    }

    fn classic_allowed_options(&self) -> Result<AllowedGroups, SettingsApiError> {
        self.classic_allowed_options_value()
            .map(|v| groups_of(&v))
            .map_err(hook_error)
    }
}

/// `add_allowed_options( $new_options, $options )` on an array: each name of each group of `new_options` is added to
/// that group of `options` unless already there (`array_search`, strict); a group that is not an array becomes one.
/// `options` `null` or `false` starts empty, as PHP's autovivification does.
pub fn add_allowed_options(new_options: &HookValue, options: HookValue) -> HookValue {
    let mut allowed = match options.read().into_owned() {
        HookValue::Array(items) => items,
        HookValue::Null | HookValue::Bool(false) => Vec::new(),
        other => return other,
    };
    let HookValue::Array(groups) = new_options.read().into_owned() else {
        return HookValue::Array(allowed);
    };
    for (page, keys) in groups {
        let HookValue::Array(keys) = keys.read().into_owned() else {
            continue;
        };
        for (_, key) in keys {
            match allowed.iter_mut().find(|(k, _)| *k == page).map(|(_, v)| v) {
                Some(HookValue::Array(names)) => {
                    if !names.iter().any(|(_, n)| identical(n, &key)) {
                        push(names, key);
                    }
                }
                Some(slot) => *slot = HookValue::Array(vec![(Key::Int(0), key)]),
                None => allowed.push((page.clone(), HookValue::Array(vec![(Key::Int(0), key)]))),
            }
        }
    }
    HookValue::Array(allowed)
}

/// An allowed options value as groups: each group that is an array, with its names that are strings or numbers.
pub fn groups_of(value: &HookValue) -> AllowedGroups {
    let HookValue::Array(groups) = value.read().into_owned() else {
        return Vec::new();
    };
    groups
        .into_iter()
        .filter_map(|(group, names)| {
            let HookValue::Array(names) = names.read().into_owned() else {
                return None;
            };
            let names = names
                .iter()
                .filter_map(|(_, n)| match n {
                    HookValue::Str(s) => Some(s.clone()),
                    HookValue::Int(i) => Some(i.to_string()),
                    _ => None,
                })
                .collect();
            Some((key_text(&group), names))
        })
        .collect()
}

fn key_text(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::Str(s) => s.clone(),
    }
}

/// PHP's `(bool)`.
pub fn truthy(value: &HookValue) -> bool {
    match &*value.read() {
        HookValue::Null | HookValue::Bool(false) | HookValue::Int(0) => false,
        HookValue::Float(f) => *f != 0.0,
        HookValue::Str(s) => !(s.is_empty() || s == "0"),
        HookValue::Bytes(b) => !(b.is_empty() || b == b"0"),
        HookValue::Array(items) => !items.is_empty(),
        _ => true,
    }
}

/// PHP's `===`.
pub fn identical(a: &HookValue, b: &HookValue) -> bool {
    match (&*a.read(), &*b.read()) {
        (HookValue::Null, HookValue::Null) => true,
        (HookValue::Bool(x), HookValue::Bool(y)) => x == y,
        (HookValue::Int(x), HookValue::Int(y)) => x == y,
        (HookValue::Float(x), HookValue::Float(y)) => x == y,
        (HookValue::Str(x), HookValue::Str(y)) => x == y,
        (HookValue::Bytes(x), HookValue::Bytes(y)) => x == y,
        (HookValue::Array(x), HookValue::Array(y)) => {
            x.len() == y.len()
                && x.iter()
                    .zip(y)
                    .all(|((kx, vx), (ky, vy))| kx == ky && identical(vx, vy))
        }
        (HookValue::Opaque(x), HookValue::Opaque(y)) => Rc::ptr_eq(x, y),
        _ => false,
    }
}

fn is_empty_string(value: &HookValue) -> bool {
    match value {
        HookValue::Str(s) => s.is_empty(),
        HookValue::Bytes(b) => b.is_empty(),
        _ => false,
    }
}

/// The key PHP stores for the string `s`: a canonical decimal integer becomes an integer key.
pub fn php_key(s: &str) -> Key {
    let digits = s.strip_prefix('-').unwrap_or(s);
    let canonical = s == "0"
        || (!digits.is_empty()
            && !digits.starts_with('0')
            && digits.bytes().all(|b| b.is_ascii_digit()));
    match canonical.then(|| s.parse::<i64>().ok()).flatten() {
        Some(i) => Key::Int(i),
        None => Key::Str(s.to_owned()),
    }
}

/// The key `$array[ $value ]` reads, for the scalars `isset()` takes.
fn name_key(value: &HookValue) -> Option<Key> {
    Some(match &*value.read() {
        HookValue::Null => Key::Str(String::new()),
        HookValue::Bool(b) => Key::Int(i64::from(*b)),
        HookValue::Int(i) => Key::Int(*i),
        HookValue::Float(f) => Key::Int(f.trunc() as i64),
        HookValue::Str(s) => php_key(s),
        _ => return None,
    })
}

/// PHP's `(array)` of a value: `null` is empty, an array itself, anything else a one-element list.
fn cast_array(value: &HookValue) -> Vec<(Key, HookValue)> {
    match value.read().into_owned() {
        HookValue::Null => Vec::new(),
        HookValue::Array(items) => items,
        other => vec![(Key::Int(0), other)],
    }
}

fn get<'a, V>(items: &'a [(Key, V)], key: &Key) -> Option<&'a V> {
    items.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// `$array[] = $value`: the next integer key after the largest (0 for none).
fn push(items: &mut Vec<(Key, HookValue)>, value: HookValue) {
    let next = items
        .iter()
        .filter_map(|(k, _)| match k {
            Key::Int(i) => Some(*i),
            Key::Str(_) => None,
        })
        .max()
        .map_or(0, |max| max.saturating_add(1).max(0));
    items.push((Key::Int(next), value));
}

/// `array_count_values( array_filter( (array) $names, 'is_string' ) )`, in first-seen order.
fn count_strings(names: &HookValue) -> Vec<(Key, i64)> {
    let mut counts: Vec<(Key, i64)> = Vec::new();
    for (_, name) in cast_array(names) {
        let HookValue::Str(name) = &*name.read() else {
            continue;
        };
        let key = php_key(name);
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some((_, c)) => *c += 1,
            None => counts.push((key, 1)),
        }
    }
    counts
}

/// A numeric string's value, as PHP 8 reads one (surrounding whitespace allowed).
fn numeric(s: &str) -> Option<f64> {
    let t = s.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c'));
    if t.is_empty()
        || !t
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'))
    {
        return None;
    }
    t.parse::<f64>().ok()
}

/// PHP 8's loose `$value < $number`.
fn less_than(value: &HookValue, number: i64) -> bool {
    match &*value.read() {
        HookValue::Null => number != 0,
        HookValue::Bool(b) => !*b && number != 0,
        HookValue::Int(i) => *i < number,
        HookValue::Float(f) => *f < number as f64,
        HookValue::Str(s) => match numeric(s) {
            Some(n) => n < number as f64,
            None => s.as_bytes() < number.to_string().as_bytes(),
        },
        HookValue::Bytes(b) => b.as_slice() < number.to_string().as_bytes(),
        HookValue::Array(_) => false,
        // An object compared with a number is 1.
        HookValue::Opaque(_) => 1 < number,
    }
}
