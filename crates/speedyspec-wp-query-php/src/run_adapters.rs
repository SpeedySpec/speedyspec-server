//! The run side's ports over PHP (Adapter), and the container keys they are bound at.
//!
//! Each adapter answers from the PHP function WordPress itself calls, when it is declared, and otherwise gives its
//! contract's neutral answer (a worker that has not loaded that part of WordPress):
//!
//! - [`PhpComments`], `_prime_comment_caches()` and `get_comment()`;
//! - [`PhpMenuItems`], `update_menu_item_cache()`;
//! - [`PhpPostMimeTypes`], `wp_post_mime_type_where()`;
//! - [`PhpSqlText`], `$wpdb->placeholder_escape()`, `$wpdb->remove_placeholder_escape()` and `esc_sql()`;
//! - [`PhpMicrotime`], PHP's own `microtime()`, which follows the compat recorder's frozen clock;
//! - [`PhpHookRegistry`], `remove_all_filters()`;
//! - for the contracts the run side reuses, each an Adapter of the posts-contracts or i18n-contracts trait:
//!   [`PhpPostTypes`] and [`PhpPostStatuses`] (`$wp_post_types` and `$wp_post_statuses`, read live, empty while
//!   unset), [`PhpStickyPosts`] (`get_posts()`, and `query()` through `new WP_Query()`; `array()` while undeclared),
//!   [`PhpClock`] (`current_time()`, `get_date_from_gmt()`, `get_gmt_from_date()`, `strtotime()`) and
//!   [`PhpLocaleStrings`] (`__()`, `_x()`);
//! - [`PhpObjectCache`], the `wp_cache_*()` functions (a miss, and no write, while `wp_cache_get()` is undeclared),
//!   under [`PhpValueCache`], which carries the PHP objects in its answers as `PhpValue`s (Decorator).
//!
//! The keys are the query area's own (`SpeedySpec\WpQuery\…`), never posts-php's, whose bindings a fallback here
//! must not replace. A PHP exception an adapter meets is kept for the native function to rethrow, and once one is
//! kept no more PHP runs through them.

use std::rc::Rc;

use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::to_php_string;
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookError, HookValue};
use speedyspec_wp_i18n_contracts::{LocaleStrings, PortError};
use speedyspec_wp_object_cache_contracts::{ObjectCache, ObjectCacheError};
use speedyspec_wp_posts_contracts::{
    Clock, PostError, PostQuery, PostStatusName, PostStatusObject, PostStatuses, PostType,
    PostTypeName, PostTypes,
};
use speedyspec_wp_query::{PlainSqlText, SystemMicrotime, UtcClock};
use speedyspec_wp_query_contracts::{
    Comments, HookRegistry, MenuItems, PostMimeTypes, QueryClock, QueryError, SqlText,
};

use crate::adapters::{Resolved, bytes_of, exists, is_parked, stopped, thrown_error};
use crate::codec::{Thrown, from_php, helper, hook_in, hook_out, php, string};
use crate::query_adapters::{arg, list, ran};

pub use speedyspec_wp_query_contracts::COMMENTS;

/// The key the post MIME type port is bound at.
pub const POST_MIME_TYPES: &str = "SpeedySpec\\WpQuery\\PostMimeTypes";
/// The key the wpdb text port is bound at.
pub const SQL_TEXT: &str = "SpeedySpec\\WpQuery\\SqlText";
/// The key the `microtime()` port is bound at.
pub const QUERY_CLOCK: &str = "SpeedySpec\\WpQuery\\QueryClock";
/// The key the menu item cache port is bound at.
pub const MENU_ITEMS: &str = "SpeedySpec\\WpQuery\\MenuItems";
/// The key the hook registry port is bound at.
pub const HOOK_REGISTRY: &str = "SpeedySpec\\WpQuery\\HookRegistry";
/// The key the post types registry is bound at.
pub const POST_TYPES: &str = "SpeedySpec\\WpQuery\\PostTypes";
/// The key the post statuses registry is bound at.
pub const POST_STATUSES: &str = "SpeedySpec\\WpQuery\\PostStatuses";
/// The key the sticky posts' nested query is bound at.
pub const STICKY_POSTS: &str = "SpeedySpec\\WpQuery\\StickyPosts";
/// The key the clock is bound at.
pub const CLOCK: &str = "SpeedySpec\\WpQuery\\Clock";
/// The key the locale strings (`__()`) are bound at.
pub const LOCALE_STRINGS: &str = "SpeedySpec\\WpQuery\\LocaleStrings";
/// The key the object cache is bound at.
pub const OBJECT_CACHE: &str = "SpeedySpec\\WpQuery\\ObjectCache";

/// `$name( ...$args )` as PHP answers it, or `None` where the function is not declared (or an exception is kept).
fn ask(name: &str, args: &[Value]) -> Result<Option<PhpValue>, QueryError> {
    if is_parked() {
        return Err(stopped());
    }
    if !exists(name) {
        return Ok(None);
    }
    ran(|| php(name, args)).map(Some)
}

/// A query failure as posts-contracts report it: the exception stays kept for the native function.
fn post_error(e: QueryError) -> PostError {
    PostError::Hook(HookError::message(e.to_string()))
}

/// A query failure as i18n-contracts report it.
fn port_error(e: QueryError) -> PortError {
    PortError::message(e.to_string())
}

/// `_prime_comment_caches( $ids ); array_map( 'get_comment', $ids )`, WordPress's own.
pub struct PhpComments;

impl Comments for PhpComments {
    fn feed_comments(&self, ids: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        if is_parked() {
            return Err(stopped());
        }
        if !exists("_prime_comment_caches") || !exists("get_comment") {
            return Ok(Vec::new());
        }
        let given = ids.iter().map(arg).collect::<Result<Vec<_>, _>>()?;
        let comments = ran(|| helper("query_feed_comments", &[list(given)]))?;
        Ok(match comments {
            PhpValue::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
            _ => Vec::new(),
        })
    }
}

/// `update_menu_item_cache( $posts )`, WordPress's own.
pub struct PhpMenuItems;

impl MenuItems for PhpMenuItems {
    fn update_menu_item_cache(&self, posts: &PhpValue) -> Result<(), QueryError> {
        ask("update_menu_item_cache", &[arg(posts)?]).map(|_| ())
    }
}

/// `wp_post_mime_type_where( $post_mime_types, $table_alias )`, WordPress's own.
pub struct PhpPostMimeTypes;

impl PostMimeTypes for PhpPostMimeTypes {
    fn mime_type_where(&self, types: &PhpValue, table_alias: &[u8]) -> Result<Vec<u8>, QueryError> {
        let answer = ask(
            "wp_post_mime_type_where",
            &[arg(types)?, string(table_alias)],
        )?;
        Ok(answer.map(|v| to_php_string(&v)).unwrap_or_default())
    }
}

/// `$wpdb`'s placeholder escape and `esc_sql()`, WordPress's own; the contract's neutral where `$wpdb` or
/// `esc_sql()` is missing.
pub struct PhpSqlText;

impl SqlText for PhpSqlText {
    fn placeholder_escape(&self) -> Vec<u8> {
        if is_parked() {
            return PlainSqlText.placeholder_escape();
        }
        match helper("query_placeholder_escape", &[]) {
            Ok(answer) => bytes_of(&answer).unwrap_or_default(),
            Err(thrown) => {
                thrown_error(thrown);
                Vec::new()
            }
        }
    }

    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, QueryError> {
        let answer = ran(|| helper("query_remove_placeholder_escape", &[string(text)]))?;
        Ok(match answer {
            PhpValue::Str(bytes) => bytes,
            _ => text.to_vec(),
        })
    }

    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, QueryError> {
        match ask("esc_sql", &[arg(data)?])? {
            Some(escaped) => Ok(escaped),
            None => PlainSqlText.esc_sql(data),
        }
    }
}

/// PHP's own `microtime()`, so `last_changed` follows PHP's clock (and the compat recorder's frozen one); the
/// system clock where PHP cannot answer.
pub struct PhpMicrotime;

impl QueryClock for PhpMicrotime {
    fn microtime(&self) -> Vec<u8> {
        if !is_parked()
            && let Ok(now) = php("microtime", &[])
            && let Some(bytes) = bytes_of(&now)
        {
            return bytes;
        }
        SystemMicrotime.microtime()
    }
}

/// `remove_all_filters( $hook )`, WordPress's own.
pub struct PhpHookRegistry;

impl HookRegistry for PhpHookRegistry {
    fn remove_all_filters(&self, hook: &[u8]) -> Result<(), QueryError> {
        ask("remove_all_filters", &[string(hook)]).map(|_| ())
    }

    /// `current_filter()`; `false` where it is not declared.
    fn query_current_filter(&self) -> PhpValue {
        current("current_filter")
    }

    /// `current_action()`; `false` where it is not declared.
    fn query_current_action(&self) -> PhpValue {
        current("current_action")
    }
}

/// `current_filter()` or `current_action()`, which run no callback; `false` where undeclared or once an exception
/// is kept.
fn current(name: &str) -> PhpValue {
    match ask(name, &[]) {
        Ok(Some(answer)) => answer,
        _ => PhpValue::Bool(false),
    }
}

/// A registry's objects as `[ key, get_object_vars( $object ) ]` pairs, read live from `$GLOBALS[ $global ]`; one
/// entry, or all of them.
fn registry(global: &str, name: Option<&str>) -> Vec<(String, Vec<(PhpKey, PhpValue)>)> {
    if is_parked() {
        return Vec::new();
    }
    let mut args = vec![Value::Str(global.into())];
    if let Some(name) = name {
        args.push(string(name.as_bytes()));
    }
    let answer = match helper("query_registry", &args).and_then(|v| from_php(&v)) {
        Ok(answer) => answer,
        Err(thrown) => {
            thrown_error(thrown);
            return Vec::new();
        }
    };
    let PhpValue::Array(rows) = answer else {
        return Vec::new();
    };
    rows.into_iter()
        .filter_map(|(_, row)| {
            let PhpValue::Array(mut pair) = row else {
                return None;
            };
            let properties = match pair.pop()?.1 {
                PhpValue::Array(items) => items,
                _ => Vec::new(),
            };
            let key = String::from_utf8_lossy(&to_php_string(&pair.pop()?.1)).into_owned();
            Some((key, properties))
        })
        .collect()
}

/// `$wp_post_types`, read live (Registry): empty while it is unset.
pub struct PhpPostTypes;

impl PostTypes for PhpPostTypes {
    fn post_type(&self, name: &str) -> Option<PostType> {
        registry("wp_post_types", Some(name))
            .into_iter()
            .next()
            .map(|(key, properties)| PostType::new(PostTypeName::new(key), properties))
    }

    fn post_types(&self) -> Vec<PostType> {
        registry("wp_post_types", None)
            .into_iter()
            .map(|(key, properties)| PostType::new(PostTypeName::new(key), properties))
            .collect()
    }
}

/// `$wp_post_statuses`, read live (Registry): empty while it is unset.
pub struct PhpPostStatuses;

impl PostStatuses for PhpPostStatuses {
    fn status(&self, name: &str) -> Option<PostStatusObject> {
        registry("wp_post_statuses", Some(name))
            .into_iter()
            .next()
            .map(|(key, properties)| PostStatusObject::new(PostStatusName::new(key), properties))
    }

    fn statuses(&self) -> Vec<PostStatusObject> {
        registry("wp_post_statuses", None)
            .into_iter()
            .map(|(key, properties)| PostStatusObject::new(PostStatusName::new(key), properties))
            .collect()
    }
}

/// The sticky posts' nested query: `get_posts( $args )`, and `( new WP_Query() )->query( $args )`, WordPress's own;
/// `array()` while undeclared.
///
/// Its calls run PHP (the nested query's hooks) while the outer query's state is lent, and it crosses no boundary of
/// its own: a worker binds it at [`STICKY_POSTS`](crate::STICKY_POSTS) as
/// `Boundary::new(Rc::new(PhpStickyPosts))`, never bare.
pub struct PhpStickyPosts;

impl PostQuery for PhpStickyPosts {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        if is_parked() {
            return Err(post_error(stopped()));
        }
        let given = arg(&args).map_err(post_error)?;
        ran(|| helper("query_new_query", &[given])).map_err(post_error)
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        let given = arg(&args).map_err(post_error)?;
        Ok(ask("get_posts", &[given])
            .map_err(post_error)?
            .unwrap_or(PhpValue::Array(Vec::new())))
    }
}

/// `current_time()`, `get_date_from_gmt()`, `get_gmt_from_date()`, `gmdate()` and `strtotime()`, PHP's own, so the
/// dates follow PHP's clock (the compat recorder's frozen one included) and the site's time zone options; the UTC
/// clock where WordPress's are undeclared.
pub struct PhpClock;

impl Clock for PhpClock {
    fn now_local(&self) -> Result<String, PostError> {
        match ask("current_time", &[Value::Str("mysql".into())]).map_err(post_error)? {
            Some(now) => Ok(String::from_utf8_lossy(&to_php_string(&now)).into_owned()),
            None => UtcClock.now_local(),
        }
    }

    fn now_gmt(&self) -> String {
        match php("gmdate", &[Value::Str("Y-m-d H:i:s".into())]) {
            Ok(Value::Str(now)) => now,
            _ => UtcClock.now_gmt(),
        }
    }

    fn date_from_gmt(&self, gmt: &[u8]) -> Result<Vec<u8>, PostError> {
        match ask("get_date_from_gmt", &[string(gmt)]).map_err(post_error)? {
            Some(local) => Ok(to_php_string(&local)),
            None => UtcClock.date_from_gmt(gmt),
        }
    }

    fn gmt_from_date(&self, local: &[u8]) -> Result<Vec<u8>, PostError> {
        match ask("get_gmt_from_date", &[string(local)]).map_err(post_error)? {
            Some(gmt) => Ok(to_php_string(&gmt)),
            None => UtcClock.gmt_from_date(local),
        }
    }

    fn timestamp(&self, datetime: &[u8]) -> Option<i64> {
        match php("strtotime", &[string(datetime)]) {
            Ok(Value::Int(t)) => Some(t),
            _ => None,
        }
    }
}

/// `__()` and `_x()`, WordPress's own (their `gettext` filters included); the text where undeclared.
pub struct PhpLocaleStrings;

impl PhpLocaleStrings {
    fn translated(name: &str, args: &[Value], text: &str) -> Result<HookValue, PortError> {
        if is_parked() {
            return Err(port_error(stopped()));
        }
        if !exists(name) {
            return Ok(HookValue::Str(text.to_owned()));
        }
        let answer = php(name, args).map_err(|thrown| port_error(thrown_error(thrown)))?;
        hook_out(answer).map_err(|thrown| port_error(thrown_error(thrown)))
    }
}

impl LocaleStrings for PhpLocaleStrings {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        Self::translated("__", &[Value::Str(text.into())], text)
    }

    fn translate_with_context(&self, text: &str, context: &str) -> Result<HookValue, PortError> {
        Self::translated(
            "_x",
            &[Value::Str(text.into()), Value::Str(context.into())],
            text,
        )
    }
}

/// A cache failure: its exception kept for the native function, and a refusal the object cache contract can say.
fn cache_failed(thrown: Thrown) -> ObjectCacheError {
    thrown_error(thrown);
    ObjectCacheError::Unsupported("a wp_cache_*() call threw".into())
}

/// The `wp_cache_*()` functions, WordPress's (or a drop-in's) own: a miss, and no write, while `wp_cache_get()` is
/// undeclared.
pub struct PhpObjectCache;

impl PhpObjectCache {
    fn declared() -> bool {
        !is_parked() && exists("wp_cache_get")
    }

    fn call(name: &str, args: &[Value]) -> Result<Value, ObjectCacheError> {
        let args = args
            .iter()
            .map(|v| hook_in(v.clone()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(cache_failed)?;
        php(name, &args).map_err(cache_failed)
    }

    fn keyed(pairs: Vec<(Key, Value)>) -> Value {
        Value::Array(pairs)
    }

    fn flags(answer: Value, keys: impl Iterator<Item = Key>) -> Vec<(Key, bool)> {
        let read = answer.read().into_owned();
        let found: Vec<(Key, Value)> = match read {
            Value::Array(items) => items,
            _ => Vec::new(),
        };
        keys.map(|k| {
            let ok = found
                .iter()
                .find(|(key, _)| *key == k)
                .is_some_and(|(_, v)| matches!(v, Value::Bool(true)));
            (k, ok)
        })
        .collect()
    }
}

impl ObjectCache for PhpObjectCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
    ) -> Result<Option<Value>, ObjectCacheError> {
        if !Self::declared() {
            return Ok(None);
        }
        let pair = helper(
            "query_cache_get",
            &[key.clone(), group.clone(), Value::Bool(force)],
        )
        .map_err(cache_failed)?;
        let Value::Array(mut pair) = pair.read().into_owned() else {
            return Ok(None);
        };
        let value = pair.pop().map(|(_, v)| v);
        let found = pair
            .pop()
            .is_some_and(|(_, v)| matches!(v, Value::Bool(true)));
        Ok(value.filter(|_| found))
    }

    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
        reader: &mut dyn FnMut(Option<&Value>),
    ) -> Result<(), ObjectCacheError> {
        let value = self.get(key, group, force)?;
        reader(value.as_ref());
        Ok(())
    }

    fn get_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
        force: bool,
    ) -> Result<Vec<(Key, Value)>, ObjectCacheError> {
        if !Self::declared() {
            return Ok(keys
                .iter()
                .filter_map(|k| match k {
                    Value::Int(i) => Some(Key::Int(*i)),
                    Value::Str(s) => Some(Key::Str(s.clone())),
                    _ => None,
                })
                .map(|k| (k, Value::Bool(false)))
                .collect());
        }
        let answer = Self::call(
            "wp_cache_get_multiple",
            &[
                Value::Array(
                    keys.iter()
                        .enumerate()
                        .map(|(i, k)| (Key::Int(i as i64), k.clone()))
                        .collect(),
                ),
                group.clone(),
                Value::Bool(force),
            ],
        )?;
        Ok(match answer.read().into_owned() {
            Value::Array(items) => items,
            _ => Vec::new(),
        })
    }

    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<Value> {
        self.get(key, group, false).ok().flatten()
    }

    fn add(
        &self,
        key: &HookValue,
        data: Value,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        if !Self::declared() {
            return Ok(false);
        }
        let answer = Self::call(
            "wp_cache_add",
            &[key.clone(), data, group.clone(), Value::Int(expire)],
        )?;
        Ok(matches!(answer, Value::Bool(true)))
    }

    fn add_multiple(
        &self,
        data: Vec<(Key, Value)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        let keys: Vec<Key> = data.iter().map(|(k, _)| k.clone()).collect();
        if !Self::declared() {
            return Ok(keys.into_iter().map(|k| (k, false)).collect());
        }
        let answer = Self::call(
            "wp_cache_add_multiple",
            &[Self::keyed(data), group.clone(), Value::Int(expire)],
        )?;
        Ok(Self::flags(answer, keys.into_iter()))
    }

    fn set(
        &self,
        key: &HookValue,
        data: Value,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        if !Self::declared() {
            return Ok(false);
        }
        let answer = Self::call(
            "wp_cache_set",
            &[key.clone(), data, group.clone(), Value::Int(expire)],
        )?;
        Ok(matches!(answer, Value::Bool(true)))
    }

    fn set_multiple(
        &self,
        data: Vec<(Key, Value)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        let keys: Vec<Key> = data.iter().map(|(k, _)| k.clone()).collect();
        if !Self::declared() {
            return Ok(keys.into_iter().map(|k| (k, false)).collect());
        }
        let answer = Self::call(
            "wp_cache_set_multiple",
            &[Self::keyed(data), group.clone(), Value::Int(expire)],
        )?;
        Ok(Self::flags(answer, keys.into_iter()))
    }

    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        if !Self::declared() {
            return Ok(false);
        }
        let answer = Self::call("wp_cache_delete", &[key.clone(), group.clone()])?;
        Ok(matches!(answer, Value::Bool(true)))
    }

    fn delete_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        if !Self::declared() {
            return Ok(Vec::new());
        }
        let listed = Value::Array(
            keys.iter()
                .enumerate()
                .map(|(i, k)| (Key::Int(i as i64), k.clone()))
                .collect(),
        );
        let answer = Self::call("wp_cache_delete_multiple", &[listed, group.clone()])?;
        Ok(match answer.read().into_owned() {
            Value::Array(items) => items
                .into_iter()
                .map(|(k, v)| (k, matches!(v, Value::Bool(true))))
                .collect(),
            _ => Vec::new(),
        })
    }

    fn add_global_groups(&self, groups: &[HookValue]) {
        if Self::declared() {
            let _ = Self::call(
                "wp_cache_add_global_groups",
                &[Value::Array(
                    groups
                        .iter()
                        .enumerate()
                        .map(|(i, g)| (Key::Int(i as i64), g.clone()))
                        .collect(),
                )],
            );
        }
    }

    fn is_persistent(&self) -> bool {
        !is_parked()
            && exists("wp_using_ext_object_cache")
            && matches!(php("wp_using_ext_object_cache", &[]), Ok(Value::Bool(true)))
    }
}

/// The object cache with the PHP objects in its answers carried as `PhpValue`s (Decorator), so the query cache reads
/// a cached `WP_Post` or `stdClass` as the rules carry PHP objects. Writes pass through, except while a PHP failure
/// is kept: then nothing is written, as WordPress writes nothing after the exception.
pub struct PhpValueCache {
    inner: Rc<dyn ObjectCache>,
}

impl PhpValueCache {
    pub fn new(inner: Rc<dyn ObjectCache>) -> PhpValueCache {
        PhpValueCache { inner }
    }
}

/// A cached value as the rules read it; a PHP failure is kept and reads as a miss (`false`).
fn read_out(value: Value) -> Value {
    if is_parked() {
        return Value::Bool(false);
    }
    hook_out(value).unwrap_or_else(|thrown| {
        thrown_error(thrown);
        Value::Bool(false)
    })
}

impl ObjectCache for PhpValueCache {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
    ) -> Result<Option<Value>, ObjectCacheError> {
        Ok(self.inner.get(key, group, force)?.map(read_out))
    }

    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
        reader: &mut dyn FnMut(Option<&Value>),
    ) -> Result<(), ObjectCacheError> {
        let value = self.get(key, group, force)?;
        reader(value.as_ref());
        Ok(())
    }

    fn get_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
        force: bool,
    ) -> Result<Vec<(Key, Value)>, ObjectCacheError> {
        Ok(self
            .inner
            .get_multiple(keys, group, force)?
            .into_iter()
            .map(|(k, v)| (k, read_out(v)))
            .collect())
    }

    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<Value> {
        self.inner.peek(key, group).map(read_out)
    }

    fn add(
        &self,
        key: &HookValue,
        data: Value,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        if is_parked() {
            return Ok(false);
        }
        self.inner.add(key, data, group, expire)
    }

    fn add_multiple(
        &self,
        data: Vec<(Key, Value)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        if is_parked() {
            return Ok(data.into_iter().map(|(k, _)| (k, false)).collect());
        }
        self.inner.add_multiple(data, group, expire)
    }

    fn set(
        &self,
        key: &HookValue,
        data: Value,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        if is_parked() {
            return Ok(false);
        }
        self.inner.set(key, data, group, expire)
    }

    fn set_multiple(
        &self,
        data: Vec<(Key, Value)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        if is_parked() {
            return Ok(data.into_iter().map(|(k, _)| (k, false)).collect());
        }
        self.inner.set_multiple(data, group, expire)
    }

    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        if is_parked() {
            return Ok(false);
        }
        self.inner.delete(key, group)
    }

    fn delete_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        if is_parked() {
            return Ok(Vec::new());
        }
        self.inner.delete_multiple(keys, group)
    }

    fn add_global_groups(&self, groups: &[HookValue]) {
        self.inner.add_global_groups(groups)
    }

    fn is_persistent(&self) -> bool {
        self.inner.is_persistent()
    }
}

impl Comments for Resolved<dyn Comments> {
    fn feed_comments(&self, ids: &[PhpValue]) -> Result<Vec<PhpValue>, QueryError> {
        self.port()?.feed_comments(ids)
    }
}

impl MenuItems for Resolved<dyn MenuItems> {
    fn update_menu_item_cache(&self, posts: &PhpValue) -> Result<(), QueryError> {
        self.port()?.update_menu_item_cache(posts)
    }
}

impl PostMimeTypes for Resolved<dyn PostMimeTypes> {
    fn mime_type_where(&self, types: &PhpValue, table_alias: &[u8]) -> Result<Vec<u8>, QueryError> {
        self.port()?.mime_type_where(types, table_alias)
    }
}

impl SqlText for Resolved<dyn SqlText> {
    fn placeholder_escape(&self) -> Vec<u8> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.placeholder_escape()
    }

    fn remove_placeholder_escape(&self, text: &[u8]) -> Result<Vec<u8>, QueryError> {
        self.port()?.remove_placeholder_escape(text)
    }

    fn esc_sql(&self, data: &PhpValue) -> Result<PhpValue, QueryError> {
        self.port()?.esc_sql(data)
    }
}

impl QueryClock for Resolved<dyn QueryClock> {
    fn microtime(&self) -> Vec<u8> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.microtime()
    }
}

impl HookRegistry for Resolved<dyn HookRegistry> {
    fn remove_all_filters(&self, hook: &[u8]) -> Result<(), QueryError> {
        self.port()?.remove_all_filters(hook)
    }

    fn query_current_filter(&self) -> PhpValue {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.query_current_filter()
    }

    fn query_current_action(&self) -> PhpValue {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.query_current_action()
    }
}

impl PostTypes for Resolved<dyn PostTypes> {
    fn post_type(&self, name: &str) -> Option<PostType> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.post_type(name)
    }

    fn post_types(&self) -> Vec<PostType> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.post_types()
    }
}

impl PostStatuses for Resolved<dyn PostStatuses> {
    fn status(&self, name: &str) -> Option<PostStatusObject> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.status(name)
    }

    fn statuses(&self) -> Vec<PostStatusObject> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.statuses()
    }
}

impl PostQuery for Resolved<dyn PostQuery> {
    fn query(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.port().map_err(post_error)?.query(args)
    }

    fn get_posts(&self, args: PhpValue) -> Result<PhpValue, PostError> {
        self.port().map_err(post_error)?.get_posts(args)
    }
}

impl Clock for Resolved<dyn Clock> {
    fn now_local(&self) -> Result<String, PostError> {
        self.port().map_err(post_error)?.now_local()
    }

    fn now_gmt(&self) -> String {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.now_gmt()
    }

    fn date_from_gmt(&self, gmt: &[u8]) -> Result<Vec<u8>, PostError> {
        self.port().map_err(post_error)?.date_from_gmt(gmt)
    }

    fn gmt_from_date(&self, local: &[u8]) -> Result<Vec<u8>, PostError> {
        self.port().map_err(post_error)?.gmt_from_date(local)
    }

    fn timestamp(&self, datetime: &[u8]) -> Option<i64> {
        let port = self.port().unwrap_or_else(|_| self.fallback.clone());
        port.timestamp(datetime)
    }
}

impl LocaleStrings for Resolved<dyn LocaleStrings> {
    fn translate(&self, text: &str) -> Result<HookValue, PortError> {
        self.port().map_err(port_error)?.translate(text)
    }

    fn translate_with_context(&self, text: &str, context: &str) -> Result<HookValue, PortError> {
        self.port()
            .map_err(port_error)?
            .translate_with_context(text, context)
    }
}

impl ObjectCache for Resolved<dyn ObjectCache> {
    fn get(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
    ) -> Result<Option<Value>, ObjectCacheError> {
        self.cache().get(key, group, force)
    }

    fn read_with(
        &self,
        key: &HookValue,
        group: &HookValue,
        force: bool,
        reader: &mut dyn FnMut(Option<&Value>),
    ) -> Result<(), ObjectCacheError> {
        self.cache().read_with(key, group, force, reader)
    }

    fn get_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
        force: bool,
    ) -> Result<Vec<(Key, Value)>, ObjectCacheError> {
        self.cache().get_multiple(keys, group, force)
    }

    fn peek(&self, key: &HookValue, group: &HookValue) -> Option<Value> {
        self.cache().peek(key, group)
    }

    fn add(
        &self,
        key: &HookValue,
        data: Value,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        self.cache().add(key, data, group, expire)
    }

    fn add_multiple(
        &self,
        data: Vec<(Key, Value)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        self.cache().add_multiple(data, group, expire)
    }

    fn set(
        &self,
        key: &HookValue,
        data: Value,
        group: &HookValue,
        expire: i64,
    ) -> Result<bool, ObjectCacheError> {
        self.cache().set(key, data, group, expire)
    }

    fn set_multiple(
        &self,
        data: Vec<(Key, Value)>,
        group: &HookValue,
        expire: i64,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        self.cache().set_multiple(data, group, expire)
    }

    fn delete(&self, key: &HookValue, group: &HookValue) -> Result<bool, ObjectCacheError> {
        self.cache().delete(key, group)
    }

    fn delete_multiple(
        &self,
        keys: &[HookValue],
        group: &HookValue,
    ) -> Result<Vec<(Key, bool)>, ObjectCacheError> {
        self.cache().delete_multiple(keys, group)
    }

    fn add_global_groups(&self, groups: &[HookValue]) {
        self.cache().add_global_groups(groups)
    }

    fn is_persistent(&self) -> bool {
        self.cache().is_persistent()
    }
}

impl Resolved<dyn ObjectCache> {
    /// The cache bound now, or the fallback where the binding fails (the cache contract cannot say why).
    fn cache(&self) -> Rc<dyn ObjectCache> {
        self.port().unwrap_or_else(|_| self.fallback.clone())
    }
}
