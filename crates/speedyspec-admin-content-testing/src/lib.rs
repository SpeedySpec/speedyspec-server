//! The fakes the content areas' tests share (`speedyspec-admin-content`, `-posts`, `-media`, `-terms`): the ports a
//! test builds [`ContentPorts`] from: WordPress's helpers (English, a fixed admin URL, the registered post types), an
//! identity that grants a fixed set of capabilities and records every check, posts, the post editing facade, locks,
//! taxonomies, term reads and writes, comments and their writes and templates, links and their writes, the dashboard ports and pages, users, list tables, options and the write brackets, each counting its calls,
//! and the rest unreachable.
//!
//! Every hook the fakes see fired (a filter through the helpers or the shell's hooks, the answer builders' filter) is
//! written to the world's [`Journal`], in order.

mod comments;
mod dashboard;
mod dates;
mod links;
mod meta;
mod terms;

pub use comments::{
    CommentWriteCall, FakeCommentTemplates, FakeCommentWrites, FakeComments, comment,
};

pub use dashboard::{
    DashboardCalls, EventsCall, FakeClassic, FakeCommunityEvents, FakeDashboardSetup, FakeFeeds,
    FakeHappyChecks, dashboard_page,
};

pub use dates::php_date;

pub use meta::{FakeMeta, MetaUpdate};

pub use links::{BookmarkWriteCall, FakeBookmarkWrites, FakeBookmarks, bookmark};

pub use terms::{
    FakeTermWrites, FakeTerms, TermCapNames, TermWriteAnswer, TermWriteCall, default_term_caps,
    term,
};

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use speedyspec_admin::MemoryPageRegistry;
use speedyspec_admin::text::TextHelpers;
use speedyspec_admin_content::{
    ContentHelpers, ContentPorts, ContentPortsFactory, HookArg, PostTypeInfo, UploadedFile,
    php_int, php_string,
};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminPath, AnswerBuilders, AnswerFamily,
    BuiltAnswer, BulkActions, BulkHandlers, BulkOutcome, BulkRun, ClassicAdmin, ClassicEnvironment,
    CoreBuilder, DieCapture, FormPost, RouteName, ScreenEntry, ScreenScope, WriteScope,
};
use speedyspec_admin_shell::{ShellFailure, ShellHooks};
use speedyspec_operation_contracts::{Identity, Value};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_rest_contracts::RestMethod;
use speedyspec_wp_comments_contracts::{CommentTemplates, CommentWrites, Comments};
use speedyspec_wp_dashboard_contracts::{CommunityEvents, DashboardSetup, Feeds, HappyChecks};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_links_contracts::{BookmarkWrites, Bookmarks};
use speedyspec_wp_list_tables_contracts::{
    ListPart, ListParts, ListRequest, ListTableError, ListTables,
};
use speedyspec_wp_media_contracts::{AttachmentError, AttachmentWrites, UploadOutcome, Uploads};
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{Options, OptionsError};
use speedyspec_wp_posts_contracts::{
    BulkEditDone, EditRefused, Filter, MimeFilter, MimeType, Post, PostArg, PostEditing, PostError,
    PostId, PostLocks, PostObject, PostQuery, PostRef, PostReturn, PostStatusName, PostTypeArg,
    PostTypeName, PostWrites, Posts, WriteResult,
};
use speedyspec_wp_taxonomy_contracts::{
    FieldRow, Taxonomies, TaxonomyError, TaxonomyName, TaxonomyObject, TaxonomyState, TermWrites,
    Terms,
};
use speedyspec_wp_users_contracts::{
    Avatars, Nonces, User, UserError, UserField, UserId, UserProfiles, Users,
};

pub const ADMIN: &str = "https://example.test/wp-admin/";

/// The hooks fired, in order, shared by the fakes of one [`World`].
pub type Journal = Rc<RefCell<Vec<String>>>;

/// A test's answer to a filter: `Some` replaces what the fake would return (its first value argument).
pub type Respond = Rc<dyn Fn(&str, &[Value]) -> Option<Value>>;

/// A test's answer to a filter the helpers fire, by hook: `Some` replaces what the fake would return; `Err` fails it.
pub type RespondWith = Rc<dyn Fn(&str) -> Option<Result<Value, ShellFailure>>>;

/// A `unique_post_slug` call: the slug, the post, the status, the type and the parent.
pub type SlugCall = (String, i64, String, String, i64);

/// The core screens of the term family: `edit-tags` and `term`.
pub const TERM_SCREENS: &[CoreBuilder] = &[
    CoreBuilder {
        screen: "edit-tags",
        function: "wp_admin_terms_list_answer",
    },
    CoreBuilder {
        screen: "term",
        function: "wp_admin_term_edit_answer",
    },
];

/// WordPress's helpers over [`ADMIN`]: `add_query_arg()` and `remove_query_arg()` as WordPress edits a query (a key
/// already there keeps its place), `__()` as English.
#[derive(Default)]
pub struct FakeHelpers {
    pub failure: RefCell<Option<ShellFailure>>,
    /// The registered post types.
    pub types: RefCell<Vec<PostTypeInfo>>,
    pub journal: Journal,
    /// Every `apply_filters_with` call: the hook and its arguments.
    pub applied: RefCell<Vec<(String, Vec<HookArg>)>>,
    /// What a filter answers instead of its first value argument; `Err` makes it fail.
    pub respond: RefCell<Option<RespondWith>>,
    /// `$_FILES`, by field.
    pub files: RefCell<BTreeMap<String, UploadedFile>>,
    /// `get_edit_post_link( $id, 'raw' )` by id; `null` for any other.
    pub edit_links: RefCell<BTreeMap<u64, String>>,
    /// `__( $text )` by text (a translation, or a `gettext` filter); the text itself for any other.
    pub translations: RefCell<BTreeMap<String, String>>,
    /// `_x( $text, $context )` by text and context; the text itself for any other.
    pub with_context: RefCell<BTreeMap<(String, String), String>>,
    /// `_draft_or_post_title( $id )` by id; "(no title)" for any other.
    pub titles: RefCell<BTreeMap<u64, String>>,
    /// The posts `post_password_required()` is true of.
    pub password_required: RefCell<Vec<u64>>,
    /// The hooks that have callbacks (`_wp_admin_hook_has_other_callbacks()`).
    pub hooked: RefCell<Vec<String>>,
    /// `EMPTY_TRASH_DAYS`; 30, WordPress's default, when unset.
    pub trash_days: Cell<Option<u64>>,
    /// `get_user_option( $name )` by name.
    pub user_options: RefCell<BTreeMap<String, String>>,
    /// `$GLOBALS['comment']`'s comment id.
    pub global_comment: Cell<Option<u64>>,
    /// The `$GLOBALS['comment']` each `apply_filters_with` call saw, by hook.
    pub seen_comment: RefCell<Vec<(String, Option<u64>)>>,
    /// Every `define_admin_context` call's raw context, in order.
    pub admin_contexts: RefCell<Vec<Option<String>>>,
    /// What a page's `capability_callback` answers (`_wp_admin_page_capability()`), for every page; unset, the
    /// page's own capability filter or capability.
    pub page_capability: RefCell<Option<String>>,
    /// `get_user_option( $name )` as PHP gives it, by name (`false` for any other).
    pub user_option_values: RefCell<BTreeMap<String, Value>>,
    /// `wp_timezone()->getName()`; `+00:00` (WordPress's default, no `timezone_string`) when unset.
    pub site_zone: RefCell<Option<String>>,
    /// Every `wp_date()` call: the format, the timestamp and the zone.
    pub wp_dates: RefCell<Vec<(String, i64, String)>>,
    /// `get_user_locale()`; `en_US` when unset.
    pub locale: RefCell<Option<String>>,
    /// The transients, by key (`get_transient()` answers `false` for any other).
    pub transients: RefCell<BTreeMap<String, Value>>,
    /// Every `set_transient()` call: the key, the value and the expiration.
    pub set_transients: RefCell<Vec<(String, Value, i64)>>,
    /// Every `update_user_option()` call: the user, the name and the value (also kept in `user_option_values`).
    pub updated_user_options: RefCell<Vec<(u64, String, Value)>>,
    /// The users who do not belong to the current site (`get_blogs_of_user()` lacks it); everyone else does.
    pub not_members: RefCell<Vec<u64>>,
    /// Every `$GLOBALS['post_ID']` set, in order.
    pub post_id_globals: RefCell<Vec<i64>>,
    /// `get_default_comment_status( $type, $comment_type )` by comment type (`comment`, `pingback`); `open` for any
    /// other.
    pub comment_statuses: RefCell<BTreeMap<String, String>>,
    /// The post types the block editor is not used for; it is for any other.
    pub classic_editor_types: RefCell<Vec<String>>,
    /// Every `load_classic_menu` call, written to the dashboard calls as `helpers.load_classic_menu:{context}`
    /// ([`World`] shares the list with the dashboard fakes).
    pub calls: DashboardCalls,
    /// What `load_classic_menu` answers; unset, `Ok`.
    pub menu_failure: RefCell<Option<ShellFailure>>,
    /// The callbacks hooked by hook, named as `_wp_admin_callback_name()` names them, for `has_other_callbacks`; a hook
    /// of [`FakeHelpers::hook`] has one unnamed callback.
    pub callbacks: RefCell<BTreeMap<String, Vec<String>>>,
    /// `is_ssl()`.
    pub ssl: Cell<bool>,
    /// The active theme's name; unset, `Twenty Twenty-Six` (`&` escaped as `&amp;` for the markup form).
    pub theme: RefCell<Option<String>>,
    /// What `get_preferred_from_update_core()` answers (its properties).
    pub core_update: RefCell<Option<Value>>,
    /// `get_space_allowed()` and `get_space_used()`; unset, the quota check is off.
    pub quota: RefCell<Option<(f64, f64)>>,
    /// `get_user_count()` and `get_blog_count()`.
    pub network_counts: Cell<(u64, u64)>,
    /// Whether `wp_get_theme()` was kept (`load_theme`).
    pub theme_loaded: Cell<bool>,
    /// `get_the_excerpt( $id )` by id; `''` for any other.
    pub excerpts: RefCell<BTreeMap<u64, String>>,
    /// `get_the_time( 'U', $id )` by id, when it is an integer; `None` for any other.
    pub timestamps: RefCell<BTreeMap<u64, i64>>,
    /// `get_the_author_meta( 'display_name', $id )` by user id; `''` for any other.
    pub display_names: RefCell<BTreeMap<u64, String>>,
    /// The site's local time, `Y-m-d H:i:s`; unset, `2026-12-09 12:00:00`.
    pub now: RefCell<Option<String>>,
    /// Every `current_time()` format, in order.
    pub current_times: RefCell<Vec<String>>,
    /// The posts `post_loop` runs over, by the query's `post_status`, less those in its `post__not_in`.
    pub loop_posts: RefCell<BTreeMap<String, Vec<PhpValue>>>,
    /// Every `post_loop` query's arguments, as PHP gets them.
    pub loops: RefCell<Vec<PhpValue>>,
    /// The loop's global post (`$GLOBALS['post']`) while `post_loop` runs a row; `None` outside.
    pub loop_post: Cell<Option<u64>>,
    /// Every `_draft_or_post_title()` read: the post, and the loop's global post at the time.
    pub title_reads: RefCell<Vec<(u64, Option<u64>)>>,
    /// `wp_is_block_theme()`.
    pub block_theme: Cell<bool>,
    /// Each user's `user_email`, by id; `''` for any other.
    pub emails: RefCell<BTreeMap<u64, String>>,
    /// `time()`; unset, 1_796_817_600 (2026-12-09 12:00:00 UTC).
    pub timestamp: Cell<Option<i64>>,
    /// The WordPress version, raw (`wp_get_wp_version()`) and as `get_bloginfo( 'version', 'display' )` gives it;
    /// unset, `7.3`.
    pub version: RefCell<Option<String>>,
    /// Every `_wp_admin_without_hide_if_js()` call's HTML.
    pub hide_if_js: RefCell<Vec<String>>,
}

impl FakeHelpers {
    /// Hooks a callback on each of `hooks`.
    pub fn hook(&self, hooks: &[&str]) {
        self.hooked
            .borrow_mut()
            .extend(hooks.iter().map(|h| (*h).to_owned()));
    }
}

/// `urldecode()`: `+` a space, `%XX` a byte, read as UTF-8 lossily.
fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => match (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push((h * 16 + l) as u8);
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// PHP's `parse_str()`, enough for the tests: `.` and space in a top-level name as `_`, `a[b]` and `a[]` nested
/// (`a[]` appends), a later key replacing an earlier one in its place. Lists come back as maps keyed `0`, `1`, ...
fn parse_str(query: &str) -> Value {
    let mut root = Value::map(Vec::<(String, Value)>::new());
    for segment in query.split('&').filter(|s| !s.is_empty()) {
        let (key, value) = segment.split_once('=').unwrap_or((segment, ""));
        let key = url_decode(key);
        let value = Value::from(url_decode(value));
        let (base, rest) = match key.find('[') {
            Some(i) => (&key[..i], &key[i..]),
            None => (key.as_str(), ""),
        };
        if base.is_empty() {
            continue;
        }
        let base: String = base
            .chars()
            .map(|c| if c == '.' || c == ' ' { '_' } else { c })
            .collect();
        let mut path = vec![Some(base)];
        let mut rest = rest;
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let sub = &stripped[..end];
            path.push((!sub.is_empty()).then(|| sub.to_owned()));
            rest = &stripped[end + 1..];
        }
        let mut node = &mut root;
        let last = path.len() - 1;
        for (n, step) in path.into_iter().enumerate() {
            if !matches!(node, Value::Map(_)) {
                *node = Value::map(Vec::<(String, Value)>::new());
            }
            let Value::Map(map) = node else {
                unreachable!()
            };
            let name = step.unwrap_or_else(|| map.len().to_string());
            if n == last {
                map.insert(name, value.clone());
                break;
            }
            node = map
                .entry(name)
                .or_insert_with(|| Value::map(Vec::<(String, Value)>::new()));
        }
    }
    root
}

/// `number_format_i18n()` in English: thousands separated by commas.
fn number_format(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `number_format_i18n( $n, $decimals )` in English, as PHP's `number_format()` rounds: half away from zero (74.5 is
/// 75), thousands separated by commas.
fn float_format(n: f64, decimals: u32) -> String {
    let scale = 10f64.powi(i32::try_from(decimals).unwrap_or(0));
    // `f64::round` rounds half away from zero; `format!` alone would round a tie to even.
    let rounded = (n.abs() * scale).round() / scale;
    let fixed = format!("{:.*}", decimals as usize, rounded);
    let (whole, fraction) = fixed.split_once('.').unwrap_or((&fixed, ""));
    let whole = number_format(whole.parse().unwrap_or(0));
    let sign = if n < 0.0 && fixed.chars().any(|c| ('1'..='9').contains(&c)) {
        "-"
    } else {
        ""
    };
    if fraction.is_empty() {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

/// PHP's `sprintf()`, enough for the tests: `None` where PHP throws (an unknown conversion, a `%` at the end, a
/// missing argument).
fn php_sprintf(format: &str, args: &[Value]) -> Option<String> {
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut next = 0;
    let mut i = 0;
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < chars.len() && chars[*i].is_ascii_digit() {
            *i += 1;
        }
        chars[start..*i]
            .iter()
            .collect::<String>()
            .parse::<usize>()
            .ok()
    };
    while i < chars.len() {
        if chars[i] != '%' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        i += 1;
        if chars.get(i) == Some(&'%') {
            out.push('%');
            i += 1;
            continue;
        }
        // An argument number is digits then `$`.
        let save = i;
        let index = match digits(&mut i) {
            Some(n) if chars.get(i) == Some(&'$') => {
                i += 1;
                n.checked_sub(1)?
            }
            _ => {
                i = save;
                next += 1;
                next - 1
            }
        };
        let (mut left, mut pad) = (false, ' ');
        loop {
            match chars.get(i) {
                Some('-') => left = true,
                Some('0') => pad = '0',
                Some('\'') => {
                    i += 1;
                    pad = *chars.get(i)?;
                }
                _ => break,
            }
            i += 1;
        }
        let width = digits(&mut i).unwrap_or(0);
        let precision = if chars.get(i) == Some(&'.') {
            i += 1;
            Some(digits(&mut i).unwrap_or(0))
        } else {
            None
        };
        let conversion = *chars.get(i)?;
        i += 1;
        let arg = args.get(index)?;
        let text = match conversion {
            's' => {
                let text = php_string(arg);
                match precision {
                    Some(p) => text.chars().take(p).collect(),
                    None => text,
                }
            }
            'd' => php_int(arg).to_string(),
            'f' | 'F' => {
                let f: f64 = php_string(arg).trim().parse().unwrap_or(0.0);
                format!("{:.*}", precision.unwrap_or(6), f)
            }
            _ => return None,
        };
        let fill: String =
            std::iter::repeat_n(pad, width.saturating_sub(text.chars().count())).collect();
        if left {
            out.push_str(&text);
            out.push_str(&fill);
        } else {
            out.push_str(&fill);
            out.push_str(&text);
        }
    }
    Some(out)
}

/// A flat JSON object (`{"a":1,"b":"x"}`), enough for the tests; `None` for anything else.
fn flat_json(json: &str) -> Option<Value> {
    let inner = json.trim().strip_prefix('{')?.strip_suffix('}')?.trim();
    let mut out: Vec<(String, Value)> = Vec::new();
    for pair in inner.split(',').filter(|p| !p.trim().is_empty()) {
        let (key, value) = pair.split_once(':')?;
        let key = key.trim().strip_prefix('"')?.strip_suffix('"')?.to_owned();
        let value = value.trim();
        let value = if let Some(text) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
            Value::from(text)
        } else if let Ok(i) = value.parse::<i64>() {
            Value::Int(i)
        } else {
            Value::Float(value.parse().ok()?)
        };
        out.push((key, value));
    }
    Some(Value::map(out))
}

impl TextHelpers for FakeHelpers {
    fn kses_inline(&self, html: &str) -> String {
        html.to_owned()
    }
    fn strip_all_tags(&self, s: &str) -> String {
        let mut text = String::with_capacity(s.len());
        let mut in_tag = false;
        for c in s.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => text.push(c),
                _ => {}
            }
        }
        text.trim().to_owned()
    }
    fn entity_decode(&self, s: &str) -> String {
        s.replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#039;", "'")
            .replace("&#8217;", "\u{2019}")
            .replace("&#8220;", "\u{201c}")
            .replace("&#8221;", "\u{201d}")
            .replace("&hellip;", "\u{2026}")
            .replace("&#038;", "&")
            .replace("&amp;", "&")
    }
    fn admin_url(&self, path: &str) -> String {
        format!("{ADMIN}{path}")
    }
    fn validate_redirect(&self, url: &str, fallback: &str) -> String {
        // Hostless root paths pass (the host check runs only with a host); `//host` has one.
        let hostless_path = url.starts_with('/') && !url.starts_with("//");
        if hostless_path || url.starts_with("https://example.test/") {
            url.to_owned()
        } else {
            fallback.to_owned()
        }
    }
}

fn split(url: &str) -> (String, Vec<(String, String)>) {
    match url.split_once('?') {
        None => (url.to_owned(), Vec::new()),
        Some((base, query)) => (
            base.to_owned(),
            query
                .split('&')
                .filter(|p| !p.is_empty())
                .map(|p| match p.split_once('=') {
                    Some((k, v)) => (k.to_owned(), v.to_owned()),
                    None => (p.to_owned(), String::new()),
                })
                .collect(),
        ),
    }
}

fn join(base: &str, pairs: &[(String, String)]) -> String {
    if pairs.is_empty() {
        return base.to_owned();
    }
    let query: Vec<String> = pairs.iter().map(|(k, v)| format!("{k}={v}")).collect();
    format!("{base}?{}", query.join("&"))
}

impl ContentHelpers for FakeHelpers {
    fn apply_filters_with(&self, hook: &str, args: &[HookArg]) -> Result<Value, ShellFailure> {
        self.journal.borrow_mut().push(hook.to_owned());
        self.seen_comment
            .borrow_mut()
            .push((hook.to_owned(), self.global_comment.get()));
        self.applied
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        if let Some(respond) = self.respond.borrow().as_ref()
            && let Some(answer) = respond(hook)
        {
            return answer;
        }
        Ok(match args.first() {
            Some(HookArg::Value(value)) => value.clone(),
            _ => Value::Null,
        })
    }
    fn do_action_with(&self, _: &str, _: &[HookArg]) -> Result<(), ShellFailure> {
        unimplemented!()
    }
    fn translate(&self, text: &str) -> String {
        self.translations
            .borrow()
            .get(text)
            .cloned()
            .unwrap_or_else(|| text.to_owned())
    }
    fn translate_with_context(&self, text: &str, context: &str) -> String {
        self.with_context
            .borrow()
            .get(&(text.to_owned(), context.to_owned()))
            .cloned()
            .unwrap_or_else(|| text.to_owned())
    }
    fn add_query_arg(&self, args: &[(String, String)], url: &str) -> String {
        let (base, mut pairs) = split(url);
        for (key, value) in args {
            match pairs.iter_mut().find(|(k, _)| k == key) {
                Some(pair) => pair.1 = value.clone(),
                None => pairs.push((key.clone(), value.clone())),
            }
        }
        join(&base, &pairs)
    }
    fn remove_query_arg(&self, keys: &[&str], url: &str) -> String {
        let (base, pairs) = split(url);
        let kept: Vec<(String, String)> = pairs
            .into_iter()
            .filter(|(k, _)| !keys.contains(&k.as_str()))
            .collect();
        join(&base, &kept)
    }
    fn current_user_id(&self) -> u64 {
        1
    }
    fn post_type(&self, name: &str) -> Option<PostTypeInfo> {
        self.types.borrow().iter().find(|t| t.name == name).cloned()
    }
    fn post_types(&self) -> Vec<PostTypeInfo> {
        self.types.borrow().clone()
    }
    fn post_status_exists(&self, status: &str) -> bool {
        ["publish", "draft", "pending", "private", "future", "trash"].contains(&status)
    }
    fn mysql2date(&self, format: &str, date: &str, _: bool) -> String {
        // `Y-m-d H:i:s`, read for the one-letter formats the routes use.
        let part = |from: usize, to: usize| date.get(from..to).unwrap_or("").to_owned();
        match format {
            "Y" => part(0, 4),
            "m" => part(5, 7),
            "d" => part(8, 10),
            "Y/m/d" => format!("{}/{}/{}", part(0, 4), part(5, 7), part(8, 10)),
            "H" => part(11, 13),
            "i" => part(14, 16),
            "s" => part(17, 19),
            other => unimplemented!("mysql2date format {other}"),
        }
    }
    fn html_excerpt(&self, text: &str, length: usize, more: &str) -> String {
        // `wp_html_excerpt()` over text without markup: the first `length` characters, `more` when cut.
        if text.chars().count() <= length {
            return text.to_owned();
        }
        let cut: String = text.chars().take(length).collect();
        format!("{cut}{more}")
    }
    fn edit_post_link(&self, post_id: u64, _: &str) -> Option<String> {
        self.edit_links.borrow().get(&post_id).cloned()
    }
    fn uploaded_file(&self, field: &str) -> Option<UploadedFile> {
        self.files.borrow().get(field).cloned()
    }
    fn esc_url_raw(&self, url: &str) -> String {
        if url.starts_with("javascript:") {
            String::new()
        } else {
            url.replace(' ', "%20")
        }
    }
    fn kses_post(&self, html: &str) -> String {
        html.replace("<script>", "").replace("</script>", "")
    }
    fn sanitize_key(&self, key: &str) -> String {
        key.to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '_' || *c == '-')
            .collect()
    }
    fn esc_html(&self, text: &str) -> String {
        text.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&#039;")
    }
    fn translate_plural(&self, single: &str, plural: &str, n: u64) -> String {
        if n == 1 { single } else { plural }.to_owned()
    }
    fn translate_plural_with_context(&self, single: &str, plural: &str, n: u64, _: &str) -> String {
        self.translate_plural(single, plural, n)
    }
    fn number_format_i18n(&self, n: u64) -> String {
        number_format(n)
    }
    fn esc_url(&self, url: &str) -> String {
        self.esc_url_raw(url).replace('&', "&#038;")
    }
    fn sanitize_title(&self, title: &str) -> String {
        title.to_lowercase().replace(' ', "-")
    }
    fn current_time_mysql_gmt(&self) -> String {
        "2026-12-09 12:00:00".to_owned()
    }
    fn draft_or_post_title(&self, post_id: u64) -> String {
        self.title_reads
            .borrow_mut()
            .push((post_id, self.loop_post.get()));
        self.titles
            .borrow()
            .get(&post_id)
            .cloned()
            .unwrap_or_else(|| "(no title)".to_owned())
    }
    fn permalink(&self, post_id: u64) -> String {
        format!("https://example.test/?p={post_id}")
    }
    fn create_nonce(&self, action: &str) -> String {
        format!("nonce-{action}")
    }
    fn is_internal_link(&self, url: &str) -> bool {
        let url = url.to_lowercase();
        url == "https://example.test" || url.starts_with("https://example.test/")
    }
    fn post_password_required(&self, post_id: u64) -> bool {
        self.password_required.borrow().contains(&post_id)
    }
    fn hook_has_other_callbacks(&self, hook: &str) -> bool {
        self.hooked.borrow().iter().any(|h| h == hook)
    }
    fn empty_trash_days(&self) -> u64 {
        self.trash_days.get().unwrap_or(30)
    }
    fn quicktags_settings(&self, id: &str, buttons: &str) -> Value {
        Value::map([("id", Value::from(id)), ("buttons", Value::from(buttons))])
    }
    fn user_option(&self, name: &str) -> Option<String> {
        self.user_options.borrow().get(name).cloned()
    }
    /// Runs `build`, written to the journal as `enter_screen:{id}` and `exit_screen:{id}` around it.
    fn enter_screen(
        &self,
        screen_id: &str,
        build: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        self.journal
            .borrow_mut()
            .push(format!("enter_screen:{screen_id}"));
        let built = build();
        self.journal
            .borrow_mut()
            .push(format!("exit_screen:{screen_id}"));
        built
    }
    /// The posts of [`FakeHelpers::loop_posts`] under the query's `post_status`, less its `post__not_in`; the loop's
    /// hooks written to the journal (`loop_no_results`, `loop_start`, `the_post`, `loop_end`, `wp_reset_postdata`;
    /// `started` runs before `loop_start`),
    /// each row's post kept in [`FakeHelpers::loop_post`] while its row is built.
    fn post_loop(
        &self,
        args: &Value,
        started: &mut dyn FnMut() -> Result<(), AdminError>,
        row: &mut dyn FnMut(u64) -> Result<Value, AdminError>,
    ) -> Result<Vec<Value>, AdminError> {
        let args = speedyspec_admin_content::php_value(args);
        let arg = |name: &str| match &args {
            PhpValue::Array(items) => {
                speedyspec_php_serialize::semantics::get(items, name).cloned()
            }
            _ => None,
        };
        let status = match arg("post_status") {
            Some(PhpValue::Str(status)) => String::from_utf8_lossy(&status).into_owned(),
            _ => String::new(),
        };
        let excluded: Vec<i64> = match arg("post__not_in") {
            Some(PhpValue::Array(ids)) => ids
                .iter()
                .map(|(_, id)| speedyspec_php_serialize::semantics::to_php_int(id))
                .collect(),
            _ => Vec::new(),
        };
        self.loops.borrow_mut().push(args);
        let id_of = |post: &PhpValue| match post {
            PhpValue::Object { properties, .. } => {
                match speedyspec_php_serialize::semantics::get(properties, "ID") {
                    Some(PhpValue::Int(id)) => *id,
                    _ => 0,
                }
            }
            _ => 0,
        };
        let ids: Vec<i64> = self
            .loop_posts
            .borrow()
            .get(&status)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(id_of)
            .filter(|id| !excluded.contains(id))
            .collect();
        let journal = |hook: &str| self.journal.borrow_mut().push(hook.to_owned());
        if ids.is_empty() {
            journal("loop_no_results");
            return Ok(Vec::new());
        }
        if let Err(error) = started() {
            journal("wp_reset_postdata");
            return Err(error);
        }
        let previous = self.loop_post.get();
        let mut rows = Vec::with_capacity(ids.len());
        let mut failed = None;
        for (n, id) in ids.into_iter().enumerate() {
            if n == 0 {
                journal("loop_start");
            }
            let id = u64::try_from(id).unwrap_or(0);
            self.loop_post.set(Some(id));
            journal("the_post");
            match row(id) {
                Ok(value) => rows.push(value),
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        if failed.is_none() {
            journal("loop_end");
        }
        self.loop_post.set(previous);
        journal("wp_reset_postdata");
        match failed {
            Some(error) => Err(error),
            None => Ok(rows),
        }
    }
    fn with_global_comment(
        &self,
        comment_id: u64,
        build: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        let previous = self.global_comment.replace(Some(comment_id));
        self.journal
            .borrow_mut()
            .push(format!("global_comment:{comment_id}"));
        let built = build();
        self.global_comment.set(previous);
        self.journal
            .borrow_mut()
            .push(format!("restore_global_comment:{previous:?}"));
        built
    }
    /// As `_wp_dashboard_recent_comments_row()`, it leaves the comment as `$GLOBALS['comment']`.
    fn dashboard_comment_actions_html(&self, comment_id: u64) -> Option<String> {
        self.global_comment.set(Some(comment_id));
        Some(format!("<span class=\"approve\">{comment_id}</span>"))
    }
    /// Recorded (`admin_contexts`, the journal as `define_admin_context`).
    fn define_admin_context(&self, raw_context: Option<&str>) {
        self.journal
            .borrow_mut()
            .push("define_admin_context".to_owned());
        self.admin_contexts
            .borrow_mut()
            .push(raw_context.map(str::to_owned));
    }
    fn page_capability(&self, page: &AdminPage) -> String {
        if let Some(capability) = self.page_capability.borrow().as_ref() {
            return capability.clone();
        }
        match &page.capability_filter {
            Some(filter) => filter.capability(&page.capability),
            None => page.capability.clone(),
        }
    }
    /// The registered type's `cap`; `create_posts` is its `edit_posts` when the type names none, as
    /// `get_post_type_capabilities()` maps it.
    fn post_type_cap(&self, post_type: &str, cap: &str) -> Option<String> {
        let types = self.types.borrow();
        let info = types.iter().find(|t| t.name == post_type)?;
        info.caps.get(cap).cloned().or_else(|| {
            (cap == "create_posts")
                .then(|| info.caps.get("edit_posts").cloned())
                .flatten()
        })
    }
    fn network_admin_url(&self) -> String {
        format!("{ADMIN}network/")
    }
    fn user_admin_url(&self) -> String {
        format!("{ADMIN}user/")
    }
    fn get_user_option(&self, name: &str) -> Value {
        self.user_option_values
            .borrow()
            .get(name)
            .cloned()
            .unwrap_or(Value::Bool(false))
    }
    /// Written to the journal as `site_timezone` (`wp_timezone()` reads its options).
    fn site_timezone(&self) -> String {
        self.journal.borrow_mut().push("site_timezone".to_owned());
        self.site_zone
            .borrow()
            .clone()
            .unwrap_or_else(|| "+00:00".to_owned())
    }
    /// PHP's `date()` formats in English over `chrono-tz` ([`php_date`]), each call recorded.
    fn wp_date(&self, format: &str, timestamp: i64, timezone: &str) -> String {
        self.wp_dates
            .borrow_mut()
            .push((format.to_owned(), timestamp, timezone.to_owned()));
        php_date(format, timestamp, timezone)
    }
    fn user_locale(&self) -> String {
        self.locale
            .borrow()
            .clone()
            .unwrap_or_else(|| "en_US".to_owned())
    }
    /// Written to the journal as `get_transient:{key}` (its `pre_transient_*` and `transient_*` filters).
    fn get_transient(&self, key: &str) -> Option<Value> {
        self.journal
            .borrow_mut()
            .push(format!("get_transient:{key}"));
        self.transients.borrow().get(key).cloned()
    }
    /// Kept (`transients`), recorded (`set_transients`) and written to the journal as `set_transient:{key}`.
    fn set_transient(&self, key: &str, value: &Value, expiration: i64) -> bool {
        self.journal
            .borrow_mut()
            .push(format!("set_transient:{key}"));
        self.set_transients
            .borrow_mut()
            .push((key.to_owned(), value.clone(), expiration));
        self.transients
            .borrow_mut()
            .insert(key.to_owned(), value.clone());
        true
    }
    /// PHP's `strip_tags()` over simple markup: every `<…>` removed, nothing trimmed.
    fn strip_tags(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        let mut in_tag = false;
        for c in text.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => out.push(c),
                _ => {}
            }
        }
        out
    }
    /// As `esc_url_raw()`.
    fn sanitize_url(&self, url: &str) -> String {
        self.esc_url_raw(url)
    }
    /// Recorded (`updated_user_options`), kept for `get_user_option()`, written to the journal as
    /// `update_user_option:{name}`.
    fn update_user_option(&self, user: u64, name: &str, value: &Value) -> bool {
        self.journal
            .borrow_mut()
            .push(format!("update_user_option:{name}"));
        self.updated_user_options
            .borrow_mut()
            .push((user, name.to_owned(), value.clone()));
        self.user_option_values
            .borrow_mut()
            .insert(name.to_owned(), value.clone());
        true
    }
    fn is_member_of_current_blog(&self, user: u64) -> bool {
        !self.not_members.borrow().contains(&user)
    }
    fn set_post_id_global(&self, post_id: i64) {
        self.post_id_globals.borrow_mut().push(post_id);
    }
    fn default_comment_status(&self, _: &str, comment_type: &str) -> String {
        self.comment_statuses
            .borrow()
            .get(comment_type)
            .cloned()
            .unwrap_or_else(|| "open".to_owned())
    }
    fn use_block_editor_for_post_type(&self, post_type: &str) -> bool {
        !self
            .classic_editor_types
            .borrow()
            .iter()
            .any(|t| t == post_type)
    }
    /// `{format}@{post_id}`.
    fn post_time(&self, post_id: u64, format: &str) -> String {
        format!("{format}@{post_id}")
    }
    /// `wp_trim_words()` over text without markup: the first `words` words, `&hellip;` when cut.
    fn trim_words(&self, text: &str, words: i64) -> String {
        let all: Vec<&str> = text.split_whitespace().collect();
        let keep = usize::try_from(words).unwrap_or(0);
        if all.len() > keep {
            format!("{}&hellip;", all[..keep].join(" "))
        } else {
            all.join(" ")
        }
    }
    /// `_draft_or_post_title()`'s map ([`FakeHelpers::titles`]), `''` for any other.
    fn post_title(&self, post_id: u64) -> String {
        self.titles
            .borrow()
            .get(&post_id)
            .cloned()
            .unwrap_or_default()
    }
    /// `{format}#{post_id}`.
    fn post_date(&self, post_id: u64, format: &str) -> String {
        format!("{format}#{post_id}")
    }
    fn post_excerpt(&self, post_id: u64) -> String {
        self.excerpts
            .borrow()
            .get(&post_id)
            .cloned()
            .unwrap_or_default()
    }
    fn post_timestamp(&self, post_id: u64) -> Option<i64> {
        self.timestamps.borrow().get(&post_id).copied()
    }
    fn author_display_name(&self, user_id: u64) -> String {
        self.display_names
            .borrow()
            .get(&user_id)
            .cloned()
            .unwrap_or_default()
    }
    /// `Y-m-d` and `Y` of [`FakeHelpers::now`], each call recorded (and written to the journal as
    /// `current_time:{format}`).
    fn current_time(&self, format: &str) -> String {
        self.current_times.borrow_mut().push(format.to_owned());
        self.journal
            .borrow_mut()
            .push(format!("current_time:{format}"));
        let now = self
            .now
            .borrow()
            .clone()
            .unwrap_or_else(|| "2026-12-09 12:00:00".to_owned());
        match format {
            "Y-m-d" => now[..10].to_owned(),
            "Y" => now[..4].to_owned(),
            other => unimplemented!("current_time format {other}"),
        }
    }
    /// `{format}|{timestamp}`.
    fn date_i18n(&self, format: &str, timestamp: i64) -> String {
        format!("{format}|{timestamp}")
    }
    fn load_classic_menu(&self, context: AdminContext) -> Result<(), ShellFailure> {
        self.calls
            .borrow_mut()
            .push(format!("helpers.load_classic_menu:{}", context.as_str()));
        match self.menu_failure.borrow().clone() {
            Some(failure) => Err(failure),
            None => Ok(()),
        }
    }
    fn wp_parse_str(&self, query: &str) -> Value {
        self.calls
            .borrow_mut()
            .push(format!("helpers.wp_parse_str:{query}"));
        self.journal.borrow_mut().push("wp_parse_str".to_owned());
        parse_str(query)
    }
    fn has_other_callbacks(&self, hook: &str, core: &[&str]) -> bool {
        if self.hooked.borrow().iter().any(|h| h == hook) {
            return true;
        }
        self.callbacks
            .borrow()
            .get(hook)
            .is_some_and(|names| names.iter().any(|name| !core.contains(&name.as_str())))
    }
    fn ajax_url(&self) -> String {
        "/wp-admin/admin-ajax.php".to_owned()
    }
    fn is_ssl(&self) -> bool {
        self.ssl.get()
    }
    fn number_format_decimals(&self, n: f64, decimals: u32) -> String {
        float_format(n, decimals)
    }
    fn number_format(&self, n: f64, decimals: u32) -> String {
        float_format(n, decimals)
    }
    /// Written to the journal as `wp_get_theme`.
    fn load_theme(&self) {
        self.journal.borrow_mut().push("wp_get_theme".to_owned());
        self.theme_loaded.set(true);
    }
    /// Written to the journal as `theme_name:{markup}` (after `wp_get_theme` when none is kept).
    fn theme_name(&self, markup: bool) -> String {
        if !self.theme_loaded.get() {
            self.load_theme();
        }
        self.journal
            .borrow_mut()
            .push(format!("theme_name:{markup}"));
        let name = self
            .theme
            .borrow()
            .clone()
            .unwrap_or_else(|| "Twenty Twenty-Six".to_owned());
        if markup {
            name.replace('&', "&amp;")
        } else {
            name
        }
    }
    /// PHP's `sprintf()` for `%%`, `%n$`, the `-`, `0` and `'c` flags, width, precision and `s`, `d`, `f`; anything
    /// else, or a missing argument, fails as PHP throws.
    fn sprintf(&self, format: &str, args: &[Value]) -> String {
        match php_sprintf(format, args) {
            Some(text) => text,
            None => {
                self.failure
                    .borrow_mut()
                    .get_or_insert(ShellFailure::Thrown {
                        detail: format!("sprintf({format})"),
                    });
                String::new()
            }
        }
    }
    fn preferred_core_update(&self) -> Option<Value> {
        self.core_update.borrow().clone()
    }
    fn space_quota(&self) -> Option<(f64, f64)> {
        *self.quota.borrow()
    }
    fn network_counts(&self) -> (u64, u64) {
        self.network_counts.get()
    }
    /// Written to the journal as `get_bloginfo:version`.
    fn wp_version(&self) -> String {
        self.journal
            .borrow_mut()
            .push("get_bloginfo:version".to_owned());
        self.version
            .borrow()
            .clone()
            .unwrap_or_else(|| "7.3".to_owned())
    }
    /// Whether `callback` is among `callbacks[hook]`.
    fn has_callback(&self, hook: &str, callback: &str) -> bool {
        self.callbacks
            .borrow()
            .get(hook)
            .is_some_and(|names| names.iter().any(|n| n == callback))
    }
    fn network_admin_url_to(&self, path: &str) -> String {
        format!("{ADMIN}network/{path}")
    }
    /// A flat JSON object of numbers and strings as a map; anything else `null`.
    fn json_decode(&self, json: &str) -> Value {
        flat_json(json).unwrap_or(Value::Null)
    }
    fn is_block_theme(&self) -> bool {
        self.block_theme.get()
    }
    fn customize_url(&self) -> String {
        format!("{ADMIN}customize.php")
    }
    fn user_email(&self, user: u64) -> String {
        self.emails.borrow().get(&user).cloned().unwrap_or_default()
    }
    /// English, as WordPress words it (`%s min`/`mins` under an hour, `hours` under a day, else `days`), written to
    /// the journal as `human_time_diff`.
    fn human_time_diff(&self, from: i64) -> String {
        self.journal.borrow_mut().push("human_time_diff".to_owned());
        let diff = (self.now() - from).unsigned_abs();
        let (n, single, plural) = if diff < 3600 {
            ((diff as f64 / 60.0).round().max(1.0) as u64, "min", "mins")
        } else if diff < 86_400 {
            (
                (diff as f64 / 3600.0).round().max(1.0) as u64,
                "hour",
                "hours",
            )
        } else {
            (
                (diff as f64 / 86_400.0).round().max(1.0) as u64,
                "day",
                "days",
            )
        };
        format!("{n} {}", if n == 1 { single } else { plural })
    }
    fn now(&self) -> i64 {
        self.timestamp.get().unwrap_or(1_796_817_600)
    }
    fn wp_get_wp_version(&self) -> String {
        self.version
            .borrow()
            .clone()
            .unwrap_or_else(|| "7.3".to_owned())
    }
    /// Recorded (`hide_if_js`); removes each `<span class="hide-if-js">…</span>`, enough for the tests.
    fn without_hide_if_js(&self, html: &str) -> String {
        self.hide_if_js.borrow_mut().push(html.to_owned());
        let mut out = html.to_owned();
        while let Some(start) = out.find("<span class=\"hide-if-js\">") {
            let Some(end) = out[start..].find("</span>") else {
                break;
            };
            out.replace_range(start..start + end + "</span>".len(), "");
        }
        out
    }
    fn take_failure(&self) -> Option<ShellFailure> {
        self.failure.borrow_mut().take()
    }
}

/// The answer builders: the core screens, then `extra` and `plugins` (a plugin's), each time the filter fires. A screen
/// of `plugins` builds its value; any other the core builder (or the fallback).
#[derive(Default)]
pub struct FakeAnswers {
    pub extra: Vec<String>,
    pub fired: RefCell<Vec<AnswerFamily>>,
    /// A plugin's screens and what their builder answers.
    pub plugins: RefCell<Vec<(String, Value)>>,
    /// Every `build`: the screen, the fallback and the arguments.
    pub built: RefCell<Vec<(String, String, Value)>>,
    /// What `build` answers instead, as the adapter answers a plugin builder that died or threw (`wp_die` with its
    /// status, `internal_server_error` 500).
    pub fail: RefCell<Option<AdminError>>,
    pub journal: Journal,
}

impl AnswerBuilders for FakeAnswers {
    fn screens(
        &self,
        family: AnswerFamily,
        core: &[CoreBuilder],
    ) -> Result<Vec<String>, AdminError> {
        self.fired.borrow_mut().push(family);
        self.journal.borrow_mut().push(family.filter().to_owned());
        Ok(core
            .iter()
            .map(|b| b.screen.to_owned())
            .chain(self.extra.iter().cloned())
            .chain(
                self.plugins
                    .borrow()
                    .iter()
                    .map(|(screen, _)| screen.clone()),
            )
            .collect())
    }
    fn build(
        &self,
        family: AnswerFamily,
        core: &[CoreBuilder],
        screen: &str,
        fallback: &'static str,
        args: &Value,
    ) -> Result<BuiltAnswer, AdminError> {
        self.fired.borrow_mut().push(family);
        self.journal.borrow_mut().push(family.filter().to_owned());
        self.built
            .borrow_mut()
            .push((screen.to_owned(), fallback.to_owned(), args.clone()));
        if let Some(failure) = self.fail.borrow().clone() {
            return Err(failure);
        }
        if let Some((_, answer)) = self.plugins.borrow().iter().find(|(s, _)| s == screen) {
            return Ok(BuiltAnswer::Plugin(answer.clone()));
        }
        Ok(BuiltAnswer::Core(
            core.iter()
                .find(|b| b.screen == screen)
                .map_or(fallback, |b| b.function),
        ))
    }
}

/// WordPress's hooks: each filter recorded; `wp_sprintf_l` and the rest answer their first argument, unless `respond`
/// answers for them.
#[derive(Default)]
pub struct FakeHooks {
    pub filters: RefCell<Vec<String>>,
    /// Every filter applied, with its arguments.
    pub calls: RefCell<Vec<(String, Vec<Value>)>>,
    pub respond: RefCell<Option<Respond>>,
    /// A filter that fails, and how.
    pub fail: RefCell<Option<(String, ShellFailure)>>,
    pub journal: Journal,
}

impl ShellHooks for FakeHooks {
    fn apply_filters(&self, hook: &str, args: &[Value]) -> Result<Value, ShellFailure> {
        self.filters.borrow_mut().push(hook.to_owned());
        self.journal.borrow_mut().push(hook.to_owned());
        self.calls
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        if let Some((failing, failure)) = self.fail.borrow().as_ref()
            && failing == hook
        {
            return Err(failure.clone());
        }
        if let Some(respond) = self.respond.borrow().as_ref()
            && let Some(answer) = respond(hook, args)
        {
            return Ok(answer);
        }
        Ok(args.first().cloned().unwrap_or(Value::Null))
    }
    /// Recorded as a filter is (`calls`, the journal), failing as `fail` says.
    fn do_action(&self, hook: &str, args: &[Value]) -> Result<(), ShellFailure> {
        self.journal.borrow_mut().push(hook.to_owned());
        self.calls
            .borrow_mut()
            .push((hook.to_owned(), args.to_vec()));
        if let Some((failing, failure)) = self.fail.borrow().as_ref()
            && failing == hook
        {
            return Err(failure.clone());
        }
        Ok(())
    }
    fn apply_filters_with_user(
        &self,
        _: &str,
        _: &[Value],
        _: UserId,
    ) -> Result<Value, ShellFailure> {
        unimplemented!()
    }
}

/// The ports no shared piece reaches.
pub struct Unused;

/// An identity that grants the capabilities in `allowed` (whatever the arguments) and records every check.
#[derive(Default)]
pub struct FakeIdentity {
    pub allowed: RefCell<Vec<String>>,
    pub checks: RefCell<Vec<(String, Vec<Value>)>>,
    /// Ids refused whatever the capability: a check whose first argument is one of them fails.
    pub refused_ids: RefCell<Vec<i64>>,
}

impl FakeIdentity {
    pub fn allow(&self, caps: &[&str]) {
        *self.allowed.borrow_mut() = caps.iter().map(|c| (*c).to_owned()).collect();
    }
    pub fn checked(&self) -> Vec<String> {
        self.checks
            .borrow()
            .iter()
            .map(|(c, _)| c.clone())
            .collect()
    }
}

impl Identity for FakeIdentity {
    fn can(&self, _: Option<u64>, capability: &str, args: &[Value]) -> bool {
        self.checks
            .borrow_mut()
            .push((capability.to_owned(), args.to_vec()));
        if let Some(Value::Int(id)) = args.first()
            && self.refused_ids.borrow().contains(id)
        {
            return false;
        }
        self.allowed.borrow().iter().any(|c| c == capability)
    }
}

/// Posts by id, counting every read.
#[derive(Default)]
pub struct FakePosts {
    pub posts: RefCell<BTreeMap<u64, Post>>,
    pub reads: Cell<usize>,
    /// What `wp_count_posts( $type )` answers, by type; unset, an object with no status.
    pub counts: RefCell<BTreeMap<String, PhpValue>>,
    /// Whether `wp_count_posts()` fails.
    pub counts_fail: Cell<bool>,
    /// Each post's ancestors (`get_post_ancestors()`).
    pub ancestors: RefCell<BTreeMap<u64, Vec<u64>>>,
    /// How many times the ancestors were read.
    pub ancestor_reads: Cell<usize>,
}

impl FakePosts {
    pub fn add(&self, id: u64, post_type: &str) {
        self.posts.borrow_mut().insert(
            id,
            Post {
                id: PostId(id),
                post_type: PostTypeName::new(post_type),
                ..Post::default()
            },
        );
    }

    /// Adds `post` under its own id.
    pub fn insert(&self, post: Post) {
        self.posts.borrow_mut().insert(post.id.0, post);
    }
}

impl Posts for FakePosts {
    fn get(&self, id: PostRef, _: Filter) -> Result<Option<Post>, PostError> {
        self.reads.set(self.reads.get() + 1);
        let PostRef::Id(PostId(id)) = id else {
            return Ok(None);
        };
        Ok(self.posts.borrow().get(&id).cloned())
    }
    fn field(&self, _: &str, _: PostRef, _: Filter) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn status(&self, id: PostRef) -> Result<Option<PostStatusName>, PostError> {
        Ok(self.get(id, Filter::Raw)?.map(|post| post.status))
    }
    fn post_type(&self, id: PostRef) -> Result<Option<PostTypeName>, PostError> {
        Ok(self.get(id, Filter::Raw)?.map(|post| post.post_type))
    }
    fn mime_type(&self, _: PostRef) -> Result<Option<MimeType>, PostError> {
        unimplemented!()
    }
    fn ancestors(&self, id: PostRef) -> Result<Vec<PostId>, PostError> {
        self.ancestor_reads.set(self.ancestor_reads.get() + 1);
        let PostRef::Id(PostId(id)) = id else {
            return Ok(Vec::new());
        };
        Ok(self
            .ancestors
            .borrow()
            .get(&id)
            .map(|ids| ids.iter().map(|id| PostId(*id)).collect())
            .unwrap_or_default())
    }
    fn parent_id(&self, _: PostRef) -> Result<Option<PostId>, PostError> {
        unimplemented!()
    }
    fn page_by_path(&self, _: &str, _: &PostTypeArg) -> Result<Option<Post>, PostError> {
        unimplemented!()
    }
    fn page_uri(&self, _: PostRef) -> Result<Option<Vec<u8>>, PostError> {
        unimplemented!()
    }
    fn all_page_ids(&self) -> Result<Vec<PostId>, PostError> {
        unimplemented!()
    }
    fn count_posts(&self, post_type: &PostTypeName, _: &str) -> Result<PhpValue, PostError> {
        if self.counts_fail.get() {
            return Err(PostError::Db("count".into()));
        }
        Ok(self
            .counts
            .borrow()
            .get(post_type.as_str())
            .cloned()
            .unwrap_or_else(|| PhpValue::Object {
                class: "stdClass".to_owned(),
                properties: Vec::new(),
            }))
    }
    fn count_attachments(&self, _: Option<&MimeFilter>) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_date(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn last_post_modified(&self, _: &str, _: &PostTypeName) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn available_mime_types(&self, _: &PostTypeName) -> Result<Vec<MimeType>, PostError> {
        unimplemented!()
    }
    fn update_cache(&self, _: &[Post]) -> Result<(), PostError> {
        unimplemented!()
    }
    fn clean_cache(&self, _: PostId) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_caches(&self, _: &[PostId], _: bool, _: bool) -> Result<(), PostError> {
        unimplemented!()
    }
    fn prime_parent_caches(&self, _: &[PostId]) -> Result<(), PostError> {
        unimplemented!()
    }
}

impl Options for Unused {
    fn get_option(&self, _: &str, _: Option<HookValue>) -> Result<HookValue, OptionsError> {
        unimplemented!()
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(&self, _: &str, _: HookValue, _: HookValue) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

impl Metadata for Unused {
    fn add(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        unimplemented!()
    }
    fn update(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: PhpValue,
        _: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        unimplemented!()
    }
    fn delete(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: Option<PhpValue>,
        _: bool,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn get_raw(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: Option<&MetaKey>,
        _: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
    fn get_default(
        &self,
        _: &MetaType,
        _: ObjectId,
        _: &MetaKey,
        _: bool,
    ) -> Result<PhpValue, MetadataError> {
        unimplemented!()
    }
    fn exists(&self, _: &MetaType, _: ObjectId, _: &MetaKey) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn get_by_mid(&self, _: &MetaType, _: MetaId) -> Result<Option<Meta>, MetadataError> {
        unimplemented!()
    }
    fn update_by_mid(
        &self,
        _: &MetaType,
        _: MetaId,
        _: PhpValue,
        _: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn delete_by_mid(&self, _: &MetaType, _: MetaId) -> Result<bool, MetadataError> {
        unimplemented!()
    }
    fn update_cache(
        &self,
        _: &MetaType,
        _: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        unimplemented!()
    }
}

impl WriteScope for Unused {
    fn run(
        &self,
        _: &str,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
    fn without_posted_body(
        &self,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
}

impl DieCapture for Unused {
    fn run(
        &self,
        _: &str,
        _: u16,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
    fn run_until_prefilters(
        &self,
        _: &str,
        _: u16,
        _: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        unimplemented!()
    }
}

impl BulkActions for Unused {
    fn run(
        &self,
        _: &str,
        _: &BTreeMap<String, String>,
        _: &[Value],
    ) -> Result<BulkOutcome, AdminError> {
        unimplemented!()
    }
    fn in_screen(
        &self,
        _: &str,
        _: &[(String, String)],
        _: Option<&str>,
        _: &mut dyn FnMut(&dyn BulkHandlers) -> Result<Value, AdminError>,
    ) -> Result<BulkRun, AdminError> {
        unimplemented!()
    }
}

impl ClassicEnvironment for Unused {
    fn enter(
        &self,
        _: &ScreenEntry,
        _: Option<&FormPost>,
    ) -> Result<Box<dyn ScreenScope>, AdminError> {
        unimplemented!()
    }
}

impl ClassicAdmin for Unused {
    fn plugin_page_hook(&self, _: &str, _: &str) -> Option<String> {
        unimplemented!()
    }
    fn user_can_access(&self, _: &AdminPath, _: Option<u64>) -> bool {
        unimplemented!()
    }
    fn page_title(&self) -> String {
        unimplemented!()
    }
    fn page_parent(&self) -> Option<String> {
        unimplemented!()
    }
    fn resolve_legacy(&self, _: &str, _: Option<u64>) -> Option<Value> {
        unimplemented!()
    }
    fn importer_screen(&self, _: &str) -> Option<Value> {
        unimplemented!()
    }
}

/// The options, by name (`get_option()` answers the default, else `false`, for one not set).
#[derive(Default)]
pub struct FakeOptions {
    pub values: RefCell<BTreeMap<String, HookValue>>,
    pub reads: RefCell<Vec<String>>,
    /// Each read is also written here as `get_option:{name}`. Unshared by default; a test that wants a read's place
    /// among the hooks gives it the world's journal.
    pub journal: Journal,
}

impl Options for FakeOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        self.reads.borrow_mut().push(name.to_owned());
        self.journal.borrow_mut().push(format!("get_option:{name}"));
        Ok(self
            .values
            .borrow()
            .get(name)
            .cloned()
            .or(default)
            .unwrap_or(HookValue::Bool(false)))
    }
    fn add_option(
        &self,
        _: &str,
        _: HookValue,
        _: HookValue,
        _: HookValue,
    ) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn update_option(&self, _: &str, _: HookValue, _: HookValue) -> Result<bool, OptionsError> {
        unimplemented!()
    }
    fn delete_option(&self, _: &str) -> Result<bool, OptionsError> {
        unimplemented!()
    }
}

/// The write brackets, run as given, each use recorded (`run:{prefix}` or `without_posted_body`), and written to the
/// journal as `{use}:enter` and `{use}:exit` around the write.
#[derive(Default)]
pub struct FakeWriteScope {
    pub used: RefCell<Vec<String>>,
    /// A `wp_die( $message, '', $response )` met inside a `run` write: answered as `PhpWriteScope` answers it,
    /// `{prefix}_write_died` with the message's tags stripped and the response when it is 400 or more, else 500.
    pub die: RefCell<Option<(String, u16)>>,
    pub journal: Journal,
}

impl FakeWriteScope {
    fn bracket(
        &self,
        name: String,
        write: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        self.used.borrow_mut().push(name.clone());
        self.journal.borrow_mut().push(format!("{name}:enter"));
        let answer = write();
        self.journal.borrow_mut().push(format!("{name}:exit"));
        answer
    }
}

impl WriteScope for FakeWriteScope {
    fn run(
        &self,
        prefix: &str,
        write: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        let answer = self.bracket(format!("run:{prefix}"), write);
        match self.die.borrow().clone() {
            Some((message, status)) => Err(AdminError::Handler {
                code: format!("{prefix}_write_died"),
                message: FakeHelpers::default().strip_all_tags(&message),
                status: if status >= 400 { status } else { 500 },
            }),
            None => answer,
        }
    }
    fn without_posted_body(
        &self,
        write: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        self.bracket("without_posted_body".to_owned(), write)
    }
}

/// The die capture, run as given, each use recorded (its code and default status) and written to the journal as
/// `wp_die_handler` (the filter it hooks). With `die` set, the write dies inside: the capture answers it as
/// `PhpDieCapture` does, the message as given (its tags already stripped) and the response when it is an error status.
/// The upload's bracket (`run_until_prefilters`) is recorded in `until_prefilters` and written as
/// `wp_handle_upload_prefilter`; with `prefilter_die` set, a prefilter dies inside it (the message as the capture
/// gives it: raw, its Back link already dropped).
#[derive(Default)]
pub struct FakeDieCapture {
    pub runs: RefCell<Vec<(String, u16)>>,
    /// A `wp_die( $message, '', $response )` met inside the write.
    pub die: RefCell<Option<(String, u16)>>,
    pub until_prefilters: RefCell<Vec<(String, u16)>>,
    /// A `wp_die( $message, '', $response )` met in a `wp_handle_upload_prefilter` callback.
    pub prefilter_die: RefCell<Option<(String, u16)>>,
    pub journal: Journal,
}

impl DieCapture for FakeDieCapture {
    fn run(
        &self,
        code: &str,
        default_status: u16,
        write: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        self.runs
            .borrow_mut()
            .push((code.to_owned(), default_status));
        self.journal.borrow_mut().push("wp_die_handler".to_owned());
        let answer = write();
        match self.die.borrow().clone() {
            Some((message, response)) => Err(AdminError::Handler {
                code: code.to_owned(),
                message,
                status: if response >= 400 {
                    response
                } else {
                    default_status
                },
            }),
            None => answer,
        }
    }
    fn run_until_prefilters(
        &self,
        code: &str,
        default_status: u16,
        write: &mut dyn FnMut() -> Result<Value, AdminError>,
    ) -> Result<Value, AdminError> {
        self.until_prefilters
            .borrow_mut()
            .push((code.to_owned(), default_status));
        self.journal
            .borrow_mut()
            .push("wp_handle_upload_prefilter".to_owned());
        let answer = write();
        match self.prefilter_die.borrow().clone() {
            Some((message, response)) => Err(AdminError::Handler {
                code: code.to_owned(),
                message,
                status: if response >= 400 {
                    response
                } else {
                    default_status
                },
            }),
            None => answer,
        }
    }
}

/// The post editing facade: `edit_post()` records its data and answers its `post_ID` (or `refuse`); the term reads
/// answer what the test set.
#[derive(Default)]
pub struct FakeEditing {
    pub edits: RefCell<Vec<PhpValue>>,
    pub refuse: RefCell<Option<EditRefused>>,
    /// `object_term_ids( post, taxonomy )`.
    pub term_ids: RefCell<BTreeMap<(i64, String), Vec<u64>>>,
    /// `terms_to_edit( post, taxonomy )`.
    pub terms_to_edit: RefCell<BTreeMap<(i64, String), String>>,
    /// Every `unique_post_slug` call: slug, post, status, type, parent.
    pub slugs: RefCell<Vec<SlugCall>>,
    /// What `unique_post_slug` answers (the slug given, when `None`).
    pub unique: RefCell<Option<String>>,
    /// Every `bulk_edit_posts` call's data.
    pub bulk_edits: RefCell<Vec<PhpValue>>,
    /// What `bulk_edit_posts` answers.
    pub bulk_done: RefCell<BulkEditDone>,
    /// What `bulk_edit_posts` refuses with, instead.
    pub bulk_refuse: RefCell<Option<EditRefused>>,
    /// Every `ids_to_empty` call: the type and the status.
    pub emptied: RefCell<Vec<(String, String)>>,
    /// What `ids_to_empty` answers.
    pub to_empty: RefCell<Vec<u64>>,
    /// Written as `previous_status_on_untrash:{on}` for each call.
    pub journal: Journal,
    /// Every `default_post_to_edit` call: the type and `create`.
    pub defaults: RefCell<Vec<(String, bool)>>,
    /// The id the next `default_post_to_edit` gives (then one more each call); 100 when unset.
    pub next_default: Cell<Option<u64>>,
    /// The posts the facade writes, when a test wires them: `edit_post` makes an `auto-draft` a `draft`, as it saves
    /// one, and `default_post_to_edit` adds its new `auto-draft` (authored by user 1).
    pub posts: RefCell<Option<Rc<FakePosts>>>,
}

impl FakeEditing {
    /// The key `name` of the `n`th `edit_post` call's data, as PHP's `(string)` reads it.
    pub fn field(&self, n: usize, name: &str) -> Option<PhpValue> {
        match self.edits.borrow().get(n)? {
            PhpValue::Array(items) => items
                .iter()
                .find(|(k, _)| matches!(k, PhpKey::Str(key) if key == name.as_bytes()))
                .map(|(_, v)| v.clone()),
            _ => None,
        }
    }

    /// The keys of the `n`th `edit_post` call's data, in order.
    pub fn keys(&self, n: usize) -> Vec<String> {
        match self.edits.borrow().get(n) {
            Some(PhpValue::Array(items)) => items
                .iter()
                .map(|(k, _)| match k {
                    PhpKey::Str(key) => String::from_utf8_lossy(key).into_owned(),
                    PhpKey::Int(i) => i.to_string(),
                })
                .collect(),
            _ => Vec::new(),
        }
    }
}

impl PostEditing for FakeEditing {
    fn edit_post(&self, data: PhpValue) -> Result<i64, EditRefused> {
        self.edits.borrow_mut().push(data);
        if let Some(refused) = self.refuse.borrow().clone() {
            return Err(refused);
        }
        let id = match self.field(self.edits.borrow().len() - 1, "post_ID") {
            Some(PhpValue::Int(id)) => id,
            Some(PhpValue::Str(id)) => String::from_utf8_lossy(&id).parse().unwrap_or(0),
            _ => 0,
        };
        if let Some(posts) = self.posts.borrow().as_ref()
            && let Some(post) = posts
                .posts
                .borrow_mut()
                .get_mut(&u64::try_from(id).unwrap_or(0))
            && post.status.as_str() == "auto-draft"
        {
            post.status = PostStatusName::new("draft");
        }
        Ok(id)
    }
    fn default_post_to_edit(&self, post_type: &str, create: bool) -> Result<PostObject, PostError> {
        self.defaults
            .borrow_mut()
            .push((post_type.to_owned(), create));
        let id = self.next_default.get().unwrap_or(100);
        self.next_default.set(Some(id + 1));
        let post = Post {
            id: PostId(id),
            author: 1,
            post_type: PostTypeName::new(post_type),
            status: PostStatusName::new("auto-draft"),
            ..Post::default()
        };
        if let Some(posts) = self.posts.borrow().as_ref() {
            posts.insert(post.clone());
        }
        Ok(PostObject::new(post))
    }
    fn bulk_edit_posts(&self, data: PhpValue) -> Result<BulkEditDone, EditRefused> {
        self.bulk_edits.borrow_mut().push(data);
        if let Some(refused) = self.bulk_refuse.borrow().clone() {
            return Err(refused);
        }
        Ok(self.bulk_done.borrow().clone())
    }
    fn unique_post_slug(
        &self,
        slug: &str,
        post_id: i64,
        status: &str,
        post_type: &str,
        parent: i64,
    ) -> Result<String, PostError> {
        self.slugs.borrow_mut().push((
            slug.to_owned(),
            post_id,
            status.to_owned(),
            post_type.to_owned(),
            parent,
        ));
        Ok(self
            .unique
            .borrow()
            .clone()
            .unwrap_or_else(|| slug.to_owned()))
    }
    fn previous_status_on_untrash(&self, on: bool) -> Result<(), PostError> {
        self.journal
            .borrow_mut()
            .push(format!("previous_status_on_untrash:{on}"));
        Ok(())
    }
    fn ids_to_empty(&self, post_type: &str, post_status: &str) -> Result<Vec<u64>, PostError> {
        self.emptied
            .borrow_mut()
            .push((post_type.to_owned(), post_status.to_owned()));
        Ok(self.to_empty.borrow().clone())
    }
    fn object_term_ids(&self, post_id: i64, taxonomy: &str) -> Result<Vec<u64>, PostError> {
        Ok(self
            .term_ids
            .borrow()
            .get(&(post_id, taxonomy.to_owned()))
            .cloned()
            .unwrap_or_default())
    }
    fn terms_to_edit(&self, post_id: i64, taxonomy: &str) -> Result<Option<String>, PostError> {
        Ok(self
            .terms_to_edit
            .borrow()
            .get(&(post_id, taxonomy.to_owned()))
            .cloned())
    }
}

/// The post locks: `held` holds the locks of its posts, `holder` every other post's; each check counted.
#[derive(Default)]
pub struct FakeLocks {
    pub holder: Cell<Option<u64>>,
    /// The holder of each post's lock, by post.
    pub held: RefCell<BTreeMap<i64, u64>>,
    pub checks: Cell<usize>,
}

impl PostLocks for FakeLocks {
    fn check(&self, post_id: i64) -> Result<Option<u64>, PostError> {
        self.checks.set(self.checks.get() + 1);
        Ok(self
            .held
            .borrow()
            .get(&post_id)
            .copied()
            .or(self.holder.get()))
    }
    fn set(&self, _: i64) -> Result<Option<(i64, u64)>, PostError> {
        unimplemented!()
    }
}

/// The registered taxonomies, in order.
#[derive(Default)]
pub struct FakeTaxonomies {
    pub list: RefCell<Vec<TaxonomyObject>>,
}

impl FakeTaxonomies {
    /// Registers `name` for `object_types`: hierarchical or flat, shown in Quick Edit or not, assigned with `assign`.
    pub fn add(
        &self,
        name: &str,
        hierarchical: bool,
        object_types: &[&str],
        quick_edit: bool,
        assign: &str,
    ) {
        let text = |s: &str| PhpValue::Str(s.as_bytes().to_vec());
        let state = TaxonomyState {
            name: text(name),
            hierarchical: PhpValue::Bool(hierarchical),
            show_in_quick_edit: PhpValue::Bool(quick_edit),
            object_type: PhpValue::Array(
                object_types
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (PhpKey::Int(i as i64), text(t)))
                    .collect(),
            ),
            cap: PhpValue::Object {
                class: "stdClass".to_owned(),
                properties: vec![(PhpKey::Str(b"assign_terms".to_vec()), text(assign))],
            },
            ..TaxonomyState::default()
        };
        self.list.borrow_mut().push(TaxonomyObject {
            name: TaxonomyName::new(name.as_bytes().to_vec()),
            state,
        });
    }
}

impl Taxonomies for FakeTaxonomies {
    fn taxonomy(&self, name: &[u8]) -> Result<Option<TaxonomyObject>, TaxonomyError> {
        Ok(self
            .list
            .borrow()
            .iter()
            .find(|t| t.name.as_bytes() == name)
            .cloned())
    }
    fn taxonomies(&self) -> Result<Vec<TaxonomyObject>, TaxonomyError> {
        Ok(self.list.borrow().clone())
    }
    fn exists(&self, name: &[u8]) -> Result<bool, TaxonomyError> {
        Ok(self.taxonomy(name)?.is_some())
    }
    fn field(&self, _: &[u8], _: &str) -> Result<Option<PhpValue>, TaxonomyError> {
        unimplemented!()
    }
    fn fields(&self, _: &[&str]) -> Result<Vec<FieldRow>, TaxonomyError> {
        unimplemented!()
    }
}

/// Users by id, with their display names; each lookup counted.
#[derive(Default)]
pub struct FakeUsers {
    pub names: RefCell<BTreeMap<u64, String>>,
    pub lookups: Cell<usize>,
}

impl Users for FakeUsers {
    fn data_by(&self, _: &PhpValue, _: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        unimplemented!()
    }
    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        self.lookups.set(self.lookups.get() + 1);
        assert_eq!(field, UserField::Id, "users are looked up by id");
        let id: u64 = String::from_utf8_lossy(value).parse().unwrap_or(0);
        Ok(self.names.borrow().get(&id).map(|name| User {
            id: UserId(id as i64),
            login: Vec::new(),
            pass: Default::default(),
            nicename: Vec::new(),
            email: format!("user{id}@example.test").into_bytes(),
            url: Vec::new(),
            registered: Vec::new(),
            activation_key: Default::default(),
            status: 0,
            display_name: name.as_bytes().to_vec(),
            spam: None,
            deleted: None,
            extra: Vec::new(),
        }))
    }
}

/// Each user's settings (`get_user_setting()`), by name, whoever the user; every `set_user_setting()` recorded as
/// `(user, name, value)` and written to the journal (`set_user_setting:{name}={value}`).
#[derive(Default)]
pub struct FakeProfiles {
    pub settings: RefCell<BTreeMap<String, String>>,
    pub sets: RefCell<Vec<(i64, String, Option<String>)>>,
    pub journal: Journal,
}

impl UserProfiles for FakeProfiles {
    fn user_locale(&self, _: UserId) -> Result<String, UserError> {
        unimplemented!()
    }
    fn avatar_url(&self, _: UserId) -> Result<String, UserError> {
        unimplemented!()
    }
    fn user_setting(&self, _: UserId, name: &str) -> Result<Option<String>, UserError> {
        Ok(self.settings.borrow().get(name).cloned())
    }
    fn set_user_setting(
        &self,
        user: UserId,
        name: &str,
        value: Option<&str>,
    ) -> Result<bool, UserError> {
        self.sets
            .borrow_mut()
            .push((user.0, name.to_owned(), value.map(str::to_owned)));
        self.journal.borrow_mut().push(format!(
            "set_user_setting:{name}={}",
            value.unwrap_or_default()
        ));
        match value {
            Some(value) => self
                .settings
                .borrow_mut()
                .insert(name.to_owned(), value.to_owned()),
            None => self.settings.borrow_mut().remove(name),
        };
        Ok(true)
    }
}

/// Avatar URLs, `https://avatars.test/{email}?s={size}`; each call recorded as `(email, size)`.
#[derive(Default)]
pub struct FakeAvatars {
    pub calls: RefCell<Vec<(String, u32)>>,
}

impl Avatars for FakeAvatars {
    fn avatar_url(&self, email: &str, size: u32, _: &str, _: bool) -> String {
        self.calls.borrow_mut().push((email.to_owned(), size));
        format!("https://avatars.test/{email}?s={size}")
    }
    fn avatar_html(&self, email: &str, size: u32, _: &str, _: bool) -> String {
        format!("<img src='https://avatars.test/{email}?s={size}'>")
    }
}

/// `wp_create_nonce( $action )` as `nonce-{action}` (as [`FakeHelpers`]' `create_nonce`); nothing verifies.
pub struct FakeNonces;

impl Nonces for FakeNonces {
    fn create(&self, action: &str) -> String {
        format!("nonce-{action}")
    }
    fn verify(&self, _: &str, _: &str) -> Option<u8> {
        None
    }
}

/// `get_posts()`: answers `rows` whatever the arguments, and records each call's arguments.
#[derive(Default)]
pub struct FakePostQuery {
    pub rows: RefCell<Vec<PhpValue>>,
    pub calls: RefCell<Vec<PhpValue>>,
}

impl FakePostQuery {
    /// The argument `name` of call `n`.
    pub fn arg(&self, n: usize, name: &str) -> Option<PhpValue> {
        match self.calls.borrow().get(n)? {
            PhpValue::Array(items) => {
                speedyspec_php_serialize::semantics::get(items, name).cloned()
            }
            _ => None,
        }
    }
}

impl PostQuery for FakePostQuery {
    fn query(&self, _: PhpValue) -> Result<PhpValue, PostError> {
        unimplemented!()
    }
    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.calls.borrow_mut().push(args);
        Ok(PhpValue::Array(
            self.rows
                .borrow()
                .iter()
                .cloned()
                .enumerate()
                .map(|(i, row)| (PhpKey::Int(i as i64), row))
                .collect(),
        ))
    }
}

/// A `WP_Post` as `get_posts()` returns it, with the fields Find Posts reads.
pub fn post_row(id: i64, post_type: &str, title: &str, status: &str, date: &str) -> PhpValue {
    let text = |v: &str| PhpValue::Str(v.as_bytes().to_vec());
    let key = |k: &str| PhpKey::Str(k.as_bytes().to_vec());
    PhpValue::Object {
        class: "WP_Post".to_owned(),
        properties: vec![
            (key("ID"), PhpValue::Int(id)),
            (key("post_type"), text(post_type)),
            (key("post_title"), text(title)),
            (key("post_status"), text(status)),
            (key("post_date"), text(date)),
        ],
    }
}

/// The list tables: every request recorded; `row` answers the `row` part, `parts` any requested part by its key
/// (`row`, `parentOptions`, `pagination`, an `Extra`'s name, ...), `fail` refuses to prepare the table.
#[derive(Default)]
pub struct FakeListTables {
    pub requests: RefCell<Vec<ListRequest>>,
    pub row: RefCell<Option<Value>>,
    pub parts: RefCell<BTreeMap<String, Value>>,
    pub fail: Cell<bool>,
}

/// The key a part answers under.
fn part_key(part: &ListPart) -> String {
    match part {
        ListPart::Row { .. } => "row",
        ListPart::Rows { .. } => "rows",
        ListPart::Items => "items",
        ListPart::Pagination { .. } => "pagination",
        ListPart::Views => "views",
        ListPart::ParentOptions { .. } => "parentOptions",
        ListPart::Columns => "columns",
        ListPart::Extra(name) => name,
    }
    .to_owned()
}

impl ListTables for FakeListTables {
    fn build(&self, request: &ListRequest) -> Result<ListParts, ListTableError> {
        self.requests.borrow_mut().push(request.clone());
        if self.fail.get() {
            return Err(ListTableError::Failed {
                table: "posts".to_owned(),
            });
        }
        let mut parts = BTreeMap::new();
        if let Some(row) = self.row.borrow().clone() {
            parts.insert("row".to_owned(), row);
        }
        for part in &request.parts {
            let key = part_key(part);
            if let Some(value) = self.parts.borrow().get(&key) {
                parts.insert(key, value.clone());
            }
            // `Views` answers `views` and `viewsHtml`.
            if matches!(part, ListPart::Views)
                && let Some(value) = self.parts.borrow().get("viewsHtml")
            {
                parts.insert("viewsHtml".to_owned(), value.clone());
            }
        }
        Ok(ListParts(parts))
    }
}

/// The post writes: `trash`, `untrash` and `delete` recorded in the journal (`{method}:{id}`, `delete:{id}:{force}`),
/// each answering the post (as WordPress does) unless its id is in `falsy`, where it answers `false`.
#[derive(Default)]
pub struct FakePostWrites {
    pub falsy: RefCell<Vec<i64>>,
    /// Every call, as written to the journal.
    pub calls: RefCell<Vec<String>>,
    pub journal: Journal,
}

impl FakePostWrites {
    fn answer(&self, call: String, id: i64) -> Result<PostReturn, PostError> {
        self.calls.borrow_mut().push(call.clone());
        self.journal.borrow_mut().push(call);
        if self.falsy.borrow().contains(&id) {
            return Ok(PostReturn::Value(PhpValue::Bool(false)));
        }
        Ok(PostReturn::Post(Box::new(PostObject::new(Post {
            id: PostId(u64::try_from(id).unwrap_or(0)),
            ..Post::default()
        }))))
    }

    /// How many calls of `method` were made.
    pub fn count(&self, method: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .filter(|c| c.split(':').next() == Some(method))
            .count()
    }
}

fn arg_id(post: &PostArg) -> i64 {
    match post {
        PostArg::Ref(PostRef::Id(PostId(id))) => i64::try_from(*id).unwrap_or(0),
        PostArg::Object(object) => i64::try_from(object.post.id.0).unwrap_or(0),
        PostArg::Ref(_) => 0,
    }
}

impl PostWrites for FakePostWrites {
    fn insert(&self, _: PhpValue, _: bool, _: bool) -> Result<WriteResult, PostError> {
        unimplemented!()
    }
    fn update(&self, _: PhpValue, _: bool, _: bool) -> Result<WriteResult, PostError> {
        unimplemented!()
    }
    fn delete(&self, post_id: i64, force: bool) -> Result<PostReturn, PostError> {
        self.answer(format!("delete:{post_id}:{force}"), post_id)
    }
    fn trash(&self, post: PostArg) -> Result<PostReturn, PostError> {
        let id = arg_id(&post);
        self.answer(format!("trash:{id}"), id)
    }
    fn untrash(&self, post: PostArg) -> Result<PostReturn, PostError> {
        let id = arg_id(&post);
        self.answer(format!("untrash:{id}"), id)
    }
    fn publish(&self, _: PostArg) -> Result<(), PostError> {
        unimplemented!()
    }
    fn check_and_publish_future(&self, _: PostArg) -> Result<(), PostError> {
        unimplemented!()
    }
    fn transition(
        &self,
        _: &PostStatusName,
        _: &PostStatusName,
        _: &PostObject,
    ) -> Result<PostObject, PostError> {
        unimplemented!()
    }
    fn stick(&self, _: i64) -> Result<(), PostError> {
        unimplemented!()
    }
    fn unstick(&self, _: i64) -> Result<(), PostError> {
        unimplemented!()
    }
    fn add_ping(&self, _: PostArg, _: &PhpValue) -> Result<Option<u64>, PostError> {
        unimplemented!()
    }
    fn set_post_type(&self, _: i64, _: &PhpValue) -> Result<Option<u64>, PostError> {
        unimplemented!()
    }
    fn delete_auto_drafts(&self) -> Result<(), PostError> {
        unimplemented!()
    }
}

/// The attachment writes (the `media` area), each call recorded and written to the journal: `delete`
/// (`attachment_delete:{id}:{force}`), answering `true` unless its id is in `falsy`; `set_parent`
/// (`set_parent:{ids,}:{parent}`), answering `rows` when set, else the number of ids; `clean_cache`
/// (`clean_cache:{id}`); `trash_ids` (`trash_ids`), answering `in_trash`. `media_trash` is the `MEDIA_TRASH` constant
/// (off by default, as WordPress's).
#[derive(Default)]
pub struct FakeAttachments {
    pub falsy: RefCell<Vec<u64>>,
    pub calls: RefCell<Vec<String>>,
    pub media_trash: Cell<bool>,
    /// What `set_parent` answers (the rows affected); `None` answers the number of ids.
    pub rows: Cell<Option<u64>>,
    /// The attachments in the Trash, as `trash_ids` answers them.
    pub in_trash: RefCell<Vec<u64>>,
    pub journal: Journal,
}

impl FakeAttachments {
    fn record(&self, call: String) {
        self.calls.borrow_mut().push(call.clone());
        self.journal.borrow_mut().push(call);
    }
}

impl AttachmentWrites for FakeAttachments {
    fn delete(&self, attachment_id: u64, force: bool) -> Result<bool, AttachmentError> {
        self.record(format!("attachment_delete:{attachment_id}:{force}"));
        Ok(!self.falsy.borrow().contains(&attachment_id))
    }
    fn set_parent(&self, ids: &[u64], parent: u64) -> Result<u64, AttachmentError> {
        let list: Vec<String> = ids.iter().map(u64::to_string).collect();
        self.record(format!("set_parent:{}:{parent}", list.join(",")));
        Ok(self.rows.get().unwrap_or(ids.len() as u64))
    }
    fn clean_cache(&self, attachment_id: u64) -> Result<(), AttachmentError> {
        self.record(format!("clean_cache:{attachment_id}"));
        Ok(())
    }
    fn media_trash(&self) -> bool {
        self.media_trash.get()
    }
    fn trash_ids(&self) -> Result<Vec<u64>, AttachmentError> {
        self.record("trash_ids".to_owned());
        Ok(self.in_trash.borrow().clone())
    }
}

/// The upload flow: `upload` recorded (`upload:{field}:{post_id}`) and answering `outcome` (the attachment 12 when
/// unset, an `AttachmentError` with `fail`); the readers answer what the test set, each read recorded.
#[derive(Default)]
pub struct FakeUploads {
    pub calls: RefCell<Vec<String>>,
    pub outcome: RefCell<Option<UploadOutcome>>,
    pub fail: Cell<bool>,
    /// `get_attached_file()` by id.
    pub files: RefCell<BTreeMap<u64, String>>,
    /// `wp_get_attachment_image_src( $id, 'thumbnail', true )[0]` by id.
    pub thumbnails: RefCell<BTreeMap<u64, String>>,
    /// `wp_get_attachment_url()` by id.
    pub urls: RefCell<BTreeMap<u64, String>>,
    pub journal: Journal,
}

impl FakeUploads {
    fn record(&self, call: String) {
        self.calls.borrow_mut().push(call.clone());
        self.journal.borrow_mut().push(call);
    }
}

impl Uploads for FakeUploads {
    fn upload(&self, field: &str, post_id: u64) -> Result<UploadOutcome, AttachmentError> {
        self.record(format!("upload:{field}:{post_id}"));
        if self.fail.get() {
            return Err(AttachmentError::Db("down".into()));
        }
        Ok(self
            .outcome
            .borrow()
            .clone()
            .unwrap_or(UploadOutcome::Uploaded(12)))
    }
    fn attached_file(&self, attachment_id: u64) -> Result<Option<String>, AttachmentError> {
        self.record(format!("attached_file:{attachment_id}"));
        Ok(self.files.borrow().get(&attachment_id).cloned())
    }
    fn image_src(
        &self,
        attachment_id: u64,
        size: &str,
        icon: bool,
    ) -> Result<Option<String>, AttachmentError> {
        self.record(format!("image_src:{attachment_id}:{size}:{icon}"));
        Ok(self.thumbnails.borrow().get(&attachment_id).cloned())
    }
    fn url(&self, attachment_id: u64) -> Result<Option<String>, AttachmentError> {
        self.record(format!("url:{attachment_id}"));
        Ok(self.urls.borrow().get(&attachment_id).cloned())
    }
}

/// What a plugin's bulk handler does when [`FakeBulk`]'s handlers are applied.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum BulkHandler {
    /// No handler: the URL passes unchanged.
    #[default]
    None,
    /// The handler answers this value.
    Answer(Value),
    /// The handler redirects there (and would exit): captured, the URL passes unchanged.
    Redirect(String),
    /// The handler throws or dies: isolated, the URL passes unchanged.
    Fails,
    /// The handler answers a `WP_Error`.
    Error(AdminError),
    /// One handler redirects there (captured), and a later one answers a `WP_Error`.
    RedirectThenError(String, AdminError),
}

/// An `in_screen` call: the screen, its query and the hook name.
pub type ScreenRun = (String, Vec<(String, String)>, Option<String>);

/// The classic screen a bulk action runs in: each `in_screen` recorded (screen, query, hook name) and written to the
/// journal as `current_screen`; each `apply` recorded and written as the filter it applies.
#[derive(Default)]
pub struct FakeBulk {
    pub screens: RefCell<Vec<ScreenRun>>,
    pub applied: RefCell<Vec<Vec<Value>>>,
    pub handler: RefCell<BulkHandler>,
    pub journal: Journal,
}

struct FakeHandlers<'a> {
    bulk: &'a FakeBulk,
    hook: String,
    redirect: RefCell<Option<String>>,
}

impl BulkHandlers for FakeHandlers<'_> {
    fn apply(&self, args: &[Value]) -> Result<Value, AdminError> {
        self.bulk.applied.borrow_mut().push(args.to_vec());
        self.bulk.journal.borrow_mut().push(self.hook.clone());
        let given = args.first().cloned().unwrap_or(Value::Null);
        match self.bulk.handler.borrow().clone() {
            BulkHandler::None | BulkHandler::Fails => Ok(given),
            BulkHandler::Answer(value) => Ok(value),
            BulkHandler::Redirect(location) => {
                self.redirect.borrow_mut().get_or_insert(location);
                Ok(given)
            }
            BulkHandler::Error(error) => Err(error),
            BulkHandler::RedirectThenError(location, error) => {
                self.redirect.borrow_mut().get_or_insert(location);
                Err(error)
            }
        }
    }
}

impl BulkActions for FakeBulk {
    fn run(
        &self,
        _: &str,
        _: &BTreeMap<String, String>,
        _: &[Value],
    ) -> Result<BulkOutcome, AdminError> {
        unimplemented!()
    }
    fn in_screen(
        &self,
        screen_id: &str,
        query: &[(String, String)],
        hook_name: Option<&str>,
        run: &mut dyn FnMut(&dyn BulkHandlers) -> Result<Value, AdminError>,
    ) -> Result<BulkRun, AdminError> {
        self.screens.borrow_mut().push((
            screen_id.to_owned(),
            query.to_vec(),
            hook_name.map(str::to_owned),
        ));
        self.journal.borrow_mut().push("current_screen".to_owned());
        let handlers = FakeHandlers {
            bulk: self,
            hook: hook_name
                .map_or_else(|| format!("handle_bulk_actions-{screen_id}"), str::to_owned),
            redirect: RefCell::new(None),
        };
        let result = run(&handlers);
        Ok(BulkRun {
            result,
            redirect: handlers.redirect.into_inner(),
        })
    }
}

/// The fakes behind one [`ContentPorts`].
pub struct World {
    pub helpers: Rc<FakeHelpers>,
    pub identity: Rc<FakeIdentity>,
    pub posts: Rc<FakePosts>,
    pub answers: Rc<FakeAnswers>,
    pub hooks: Rc<FakeHooks>,
    pub options: Rc<FakeOptions>,
    /// The metadata API: updates recorded.
    pub meta: Rc<FakeMeta>,
    pub write_scope: Rc<FakeWriteScope>,
    pub die_capture: Rc<FakeDieCapture>,
    pub editing: Rc<FakeEditing>,
    pub locks: Rc<FakeLocks>,
    pub taxonomies: Rc<FakeTaxonomies>,
    /// Bound with `terms`.
    pub terms: Rc<FakeTerms>,
    /// Bound with `terms`.
    pub term_writes: Rc<FakeTermWrites>,
    pub users: Rc<FakeUsers>,
    /// Bound with `users`.
    pub profiles: Rc<FakeProfiles>,
    pub list_tables: Rc<FakeListTables>,
    /// Bound with `avatars`.
    pub avatars: Rc<FakeAvatars>,
    /// Bound with `post-query` (the `post_query` port, whose area name in answers is `posts`).
    pub post_query: Rc<FakePostQuery>,
    /// Bound with `posts`.
    pub post_writes: Rc<FakePostWrites>,
    /// The `media` area's attachment writes.
    pub attachments: Rc<FakeAttachments>,
    /// The `uploads` area.
    pub uploads: Rc<FakeUploads>,
    pub bulk: Rc<FakeBulk>,
    /// Bound with `comments`, as are the comment writes and templates.
    pub comments: Rc<FakeComments>,
    /// Bound with `comments`.
    pub comment_writes: Rc<FakeCommentWrites>,
    /// Bound with `links`, as are the bookmark writes.
    pub bookmarks: Rc<FakeBookmarks>,
    /// Bound with `links`.
    pub bookmark_writes: Rc<FakeBookmarkWrites>,
    /// The registered admin pages.
    pub pages: Rc<MemoryPageRegistry>,
    /// `is_multisite()`.
    pub multisite: Cell<bool>,
    /// Every call of the dashboard ports, in order (shared by the four fakes).
    pub dashboard_calls: DashboardCalls,
    /// Bound with `dashboard`.
    pub dashboard: Rc<FakeDashboardSetup>,
    /// The classic screens (always bound, as phase 2's `ClassicEnvironment`).
    pub classic: Rc<FakeClassic>,
    /// Bound with `community-events`.
    pub community_events: Rc<FakeCommunityEvents>,
    /// Bound with `feeds`.
    pub feeds: Rc<FakeFeeds>,
    /// Bound with `happy-checks`.
    pub happy_checks: Rc<FakeHappyChecks>,
    /// The hooks fired, in order, by the helpers, the hooks and the answer builders.
    pub journal: Journal,
    /// Whether `posts` is bound.
    pub posts_unbound: bool,
    /// Whether `nonces` is unbound; bound by default, as the admin API binds it ([`FakeNonces`]).
    pub nonces_unbound: Cell<bool>,
    /// The optional areas bound besides `posts` (`post-editing`, `terms`, `taxonomies`, `users`, `avatars`,
    /// `post-query`, `list-tables`, `media`, `uploads`, `comments`, `links`, `dashboard`, `community-events`, `feeds`,
    /// `happy-checks`); none by default. `terms` binds the taxonomy registry and the
    /// term reads and writes; `taxonomies` the registry alone.
    pub bound: RefCell<Vec<&'static str>>,
}

impl Default for World {
    fn default() -> Self {
        let journal = Journal::default();
        let comments: Rc<FakeComments> = Rc::default();
        let dashboard_calls = DashboardCalls::default();
        World {
            helpers: Rc::new(FakeHelpers {
                journal: journal.clone(),
                calls: dashboard_calls.clone(),
                ..FakeHelpers::default()
            }),
            identity: Rc::default(),
            posts: Rc::default(),
            answers: Rc::new(FakeAnswers {
                journal: journal.clone(),
                ..FakeAnswers::default()
            }),
            hooks: Rc::new(FakeHooks {
                journal: journal.clone(),
                ..FakeHooks::default()
            }),
            options: Rc::default(),
            meta: Rc::default(),
            write_scope: Rc::new(FakeWriteScope {
                journal: journal.clone(),
                ..FakeWriteScope::default()
            }),
            die_capture: Rc::new(FakeDieCapture {
                journal: journal.clone(),
                ..FakeDieCapture::default()
            }),
            editing: Rc::new(FakeEditing {
                journal: journal.clone(),
                ..FakeEditing::default()
            }),
            locks: Rc::default(),
            taxonomies: Rc::default(),
            terms: Rc::new(FakeTerms {
                journal: journal.clone(),
                ..FakeTerms::default()
            }),
            term_writes: Rc::new(FakeTermWrites {
                journal: journal.clone(),
                ..FakeTermWrites::default()
            }),
            users: Rc::default(),
            profiles: Rc::new(FakeProfiles {
                journal: journal.clone(),
                ..FakeProfiles::default()
            }),
            list_tables: Rc::default(),
            avatars: Rc::default(),
            post_query: Rc::default(),
            post_writes: Rc::new(FakePostWrites {
                journal: journal.clone(),
                ..FakePostWrites::default()
            }),
            attachments: Rc::new(FakeAttachments {
                journal: journal.clone(),
                ..FakeAttachments::default()
            }),
            uploads: Rc::new(FakeUploads {
                journal: journal.clone(),
                ..FakeUploads::default()
            }),
            bulk: Rc::new(FakeBulk {
                journal: journal.clone(),
                ..FakeBulk::default()
            }),
            comment_writes: Rc::new(FakeCommentWrites {
                journal: journal.clone(),
                comments: Some(comments.clone()),
                ..FakeCommentWrites::default()
            }),
            comments,
            bookmarks: Rc::default(),
            bookmark_writes: Rc::new(FakeBookmarkWrites {
                journal: journal.clone(),
                ..FakeBookmarkWrites::default()
            }),
            pages: Rc::new(MemoryPageRegistry::new()),
            multisite: Cell::new(false),
            dashboard: Rc::new(FakeDashboardSetup {
                calls: dashboard_calls.clone(),
                ..FakeDashboardSetup::default()
            }),
            classic: Rc::new(FakeClassic {
                calls: dashboard_calls.clone(),
                ..FakeClassic::default()
            }),
            community_events: Rc::new(FakeCommunityEvents {
                calls: dashboard_calls.clone(),
                ..FakeCommunityEvents::default()
            }),
            feeds: Rc::new(FakeFeeds {
                calls: dashboard_calls.clone(),
                ..FakeFeeds::default()
            }),
            happy_checks: Rc::new(FakeHappyChecks {
                calls: dashboard_calls.clone(),
                ..FakeHappyChecks::default()
            }),
            dashboard_calls,
            journal,
            posts_unbound: false,
            nonces_unbound: Cell::new(false),
            bound: RefCell::default(),
        }
    }
}

impl World {
    /// A world where `post` and `page` are registered, shown in the admin, with their own capabilities.
    pub fn with_types() -> Self {
        let world = World::default();
        *world.helpers.types.borrow_mut() = vec![
            post_type("post", "edit_posts"),
            post_type("page", "edit_pages"),
            post_type("attachment", "edit_posts"),
        ];
        world
    }

    /// Binds the optional `areas` (`post-editing`, `terms`, `taxonomies`, `users`, `list-tables`, `media`, ...).
    pub fn bind(&self, areas: &[&'static str]) {
        self.bound.borrow_mut().extend_from_slice(areas);
    }

    /// Unbinds `area`.
    pub fn unbind(&self, area: &str) {
        self.bound.borrow_mut().retain(|a| *a != area);
    }

    fn is_bound(&self, area: &str) -> bool {
        self.bound.borrow().contains(&area)
    }

    /// The hooks fired so far, in order.
    pub fn fired(&self) -> Vec<String> {
        self.journal.borrow().clone()
    }

    pub fn ports(&self) -> ContentPorts {
        let unused = Rc::new(Unused);
        let editing = self.is_bound("post-editing");
        let terms = self.is_bound("terms");
        let comments = self.is_bound("comments");
        let links = self.is_bound("links");
        ContentPorts {
            identity: self.identity.clone(),
            options: self.options.clone(),
            meta: self.meta.clone(),
            hooks: self.hooks.clone(),
            helpers: self.helpers.clone(),
            write_scope: self.write_scope.clone(),
            die_capture: self.die_capture.clone(),
            bulk: self.bulk.clone(),
            answers: self.answers.clone(),
            pages: self.pages.clone(),
            classic: self.classic.clone(),
            classic_admin: unused,
            multisite: self.multisite.get(),
            nonces: (!self.nonces_unbound.get()).then(|| Rc::new(FakeNonces) as Rc<dyn Nonces>),
            profiles: self
                .is_bound("users")
                .then(|| self.profiles.clone() as Rc<dyn UserProfiles>),
            users: self
                .is_bound("users")
                .then(|| self.users.clone() as Rc<dyn Users>),
            avatars: self
                .is_bound("avatars")
                .then(|| self.avatars.clone() as Rc<dyn Avatars>),
            posts: (!self.posts_unbound).then(|| self.posts.clone() as Rc<dyn Posts>),
            post_writes: (!self.posts_unbound)
                .then(|| self.post_writes.clone() as Rc<dyn PostWrites>),
            post_query: self
                .is_bound("post-query")
                .then(|| self.post_query.clone() as Rc<dyn PostQuery>),
            post_editing: editing.then(|| self.editing.clone() as Rc<dyn PostEditing>),
            post_locks: editing.then(|| self.locks.clone() as Rc<dyn PostLocks>),
            taxonomies: (terms || self.is_bound("taxonomies"))
                .then(|| self.taxonomies.clone() as Rc<dyn Taxonomies>),
            terms: terms.then(|| self.terms.clone() as Rc<dyn Terms>),
            term_writes: terms.then(|| self.term_writes.clone() as Rc<dyn TermWrites>),
            list_tables: self
                .is_bound("list-tables")
                .then(|| self.list_tables.clone() as Rc<dyn ListTables>),
            attachments: self
                .is_bound("media")
                .then(|| self.attachments.clone() as Rc<dyn AttachmentWrites>),
            uploads: self
                .is_bound("uploads")
                .then(|| self.uploads.clone() as Rc<dyn Uploads>),
            comments: comments.then(|| self.comments.clone() as Rc<dyn Comments>),
            comment_writes: comments.then(|| self.comment_writes.clone() as Rc<dyn CommentWrites>),
            comment_templates: comments.then(|| {
                Rc::new(FakeCommentTemplates {
                    comments: self.comments.clone(),
                }) as Rc<dyn CommentTemplates>
            }),
            bookmarks: links.then(|| self.bookmarks.clone() as Rc<dyn Bookmarks>),
            bookmark_writes: links.then(|| self.bookmark_writes.clone() as Rc<dyn BookmarkWrites>),
            dashboard: self
                .is_bound("dashboard")
                .then(|| self.dashboard.clone() as Rc<dyn DashboardSetup>),
            community_events: self
                .is_bound("community-events")
                .then(|| self.community_events.clone() as Rc<dyn CommunityEvents>),
            feeds: self
                .is_bound("feeds")
                .then(|| self.feeds.clone() as Rc<dyn Feeds>),
            happy_checks: self
                .is_bound("happy-checks")
                .then(|| self.happy_checks.clone() as Rc<dyn HappyChecks>),
        }
    }

    /// The ports as the factory the registrars take.
    pub fn factory(self: &Rc<Self>) -> ContentPortsFactory {
        let world = self.clone();
        Rc::new(move || world.ports())
    }
}

/// A registered post type that is shown in the admin, whose `edit_posts` capability is `edit_cap`.
pub fn post_type(name: &str, edit_cap: &str) -> PostTypeInfo {
    PostTypeInfo {
        name: name.to_owned(),
        label: name.to_owned(),
        singular_name: name.to_owned(),
        view_item: format!("View {name}"),
        public: true,
        show_ui: true,
        hierarchical: name == "page",
        caps: BTreeMap::from([("edit_posts".to_owned(), edit_cap.to_owned())]),
        supports: Vec::new(),
    }
}

/// A `POST` call of `ss-admin-api/test` with `body`, `query` and `path` parameters.
pub fn call(body: Value, query: &[(&str, Value)], path: &[(&str, Value)]) -> AdminCall {
    AdminCall {
        route: RouteName::new("ss-admin-api/test").unwrap(),
        method: RestMethod::Post,
        path_params: path
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
        query: query
            .iter()
            .map(|(k, v)| ((*k).to_owned(), v.clone()))
            .collect(),
        body,
        user: Some(1),
        headers: BTreeMap::new(),
        raw_body: Vec::new(),
    }
}

/// `s` as a value.
pub fn s(text: &str) -> Value {
    Value::from(text)
}
