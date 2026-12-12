//! The users ports' default adapters over PHP, the parking wrappers around the Hook and options APIs, the role
//! store, roles and capabilities bound at the contracts' keys, and [`Resolved`], the proxy that resolves a port from
//! the container on every call.
//!
//! Each PHP adapter asks one of `roles.php`'s helpers, which calls WordPress's function when it is declared and
//! gives the neutral answer otherwise. An exception PHP throws inside one, or inside a hook callback or option
//! filter the rules reach, is kept ("parked") and the port answers [`UserError::Thrown`] or [`UserError::Hook`]; the
//! native function that called it rethrows the very exception (`native::guarded`).

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use speedyspec_container::Container;
use speedyspec_php::native::NativeError;
use speedyspec_php_ext::Value;
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{
    Callback, CallbackId, Count, HasFilterResult, HookApi, HookError, HookName, HookValue,
};
use speedyspec_wp_meta_contracts::{
    Meta, MetaId, MetaKey, MetaType, Metadata, MetadataError, ObjectId, UpdateOutcome,
};
use speedyspec_wp_options_contracts::{NetworkOptions, Options, OptionsError};
use speedyspec_wp_users::{
    CapabilityPorts, MapMetaCap, OptionRoleStore, RoleReader, is_super_admin,
};
use speedyspec_wp_users_contracts::{
    BlockContextFacts, Capabilities, CapabilityPosts, CapabilityTerms, Comments, Constants,
    FileMods, Notices, ObjectMeta, PostFacts, PostTypeFacts, RoleEntry, RoleSet, RoleStore, Roles,
    SiteFacts, SiteId, Sites, StatusFacts, TermFacts, Translator, UserError, UserLookup,
};

use crate::codec::{Thrown, from_php, php, string, to_php};

thread_local! {
    /// The exception a port met, for the native function that called it to rethrow.
    static PARKED: RefCell<Option<Value>> = const { RefCell::new(None) };
}

/// Keeps the first exception a port met.
pub(crate) fn park(exception: Value) {
    PARKED.with(|p| {
        p.borrow_mut().get_or_insert(exception);
    });
}

/// Whether an exception is kept that the running native function has not rethrown yet.
pub(crate) fn is_parked() -> bool {
    PARKED.with(|p| p.borrow().is_some())
}

/// The kept exception, taken once.
pub(crate) fn take_parked() -> Option<Value> {
    PARKED.with(|p| p.borrow_mut().take())
}

/// Puts back the exception an outer native call kept, once a nested one has returned.
pub(crate) fn restore_parked(exception: Value) {
    PARKED.with(|p| *p.borrow_mut() = Some(exception));
}

/// An exception's class and message, as `get_class()` and `getMessage()` give them.
pub(crate) fn describe(exception: &Value) -> (String, String) {
    let text = |value: Result<Value, Thrown>| match value.map(|v| v.read().into_owned()) {
        Ok(Value::Str(s)) => s,
        Ok(Value::Bytes(b)) => String::from_utf8_lossy(&b).into_owned(),
        _ => String::new(),
    };
    let class = text(php("get_class", std::slice::from_ref(exception)));
    let message = text(crate::codec::method(exception, "getMessage", &[]));
    (class, message)
}

/// A PHP failure as the port's error: the exception is parked for the caller to rethrow.
pub(crate) fn failed(thrown: Thrown) -> UserError {
    match thrown.0 {
        Some(exception) => {
            let (class, message) = describe(&exception);
            park(exception);
            UserError::Thrown { class, message }
        }
        None => UserError::Thrown {
            class: "Error".into(),
            message: "PHP stopped while a users port ran".into(),
        },
    }
}

/// An error while an exception is parked: a port must not give its neutral answer then, as if PHP had nothing.
pub(crate) fn not_parked() -> Result<(), UserError> {
    if is_parked() {
        return Err(UserError::Thrown {
            class: "Error".into(),
            message: "an earlier users port failed".into(),
        });
    }
    Ok(())
}

/// Runs a Rust caller's use of the area (no native function around it to rethrow): an exception parked from an
/// earlier call is dropped first, and one this call parks is its error, so nothing outlives the call. Inside a
/// native function the parked exception is left for it to rethrow.
pub(crate) fn rust_entry<T>(body: impl FnOnce() -> Result<T, UserError>) -> Result<T, UserError> {
    if crate::native::depth() > 0 {
        return body();
    }
    let _ = take_parked();
    let result = body();
    match take_parked() {
        Some(exception) => {
            let (class, message) = describe(&exception);
            Err(UserError::Thrown { class, message })
        }
        None => result,
    }
}

/// Calls one of `roles.php`'s helpers, the failure parked.
pub(crate) fn call_helper(name: &str, args: &[Value]) -> Result<Value, UserError> {
    if is_parked() {
        return Err(UserError::Thrown {
            class: "Error".into(),
            message: "an earlier users port failed".into(),
        });
    }
    crate::codec::helper(name, args)
        .map(|v| v.read().into_owned())
        .map_err(failed)
}

/// Calls a PHP function by name, the failure parked.
pub(crate) fn call_php(name: &str, args: &[Value]) -> Result<Value, UserError> {
    if is_parked() {
        return Err(UserError::Thrown {
            class: "Error".into(),
            message: "an earlier users port failed".into(),
        });
    }
    php(name, args)
        .map(|v| v.read().into_owned())
        .map_err(failed)
}

/// `$object->$name( ...$args )` for a public method, the failure parked.
pub(crate) fn call_method(object: &Value, name: &str, args: &[Value]) -> Result<Value, UserError> {
    not_parked()?;
    crate::codec::method(object, name, args)
        .map(|v| v.read().into_owned())
        .map_err(failed)
}

/// Whether PHP declares the function `name` (and nothing is parked).
pub(crate) fn exists(name: &str) -> bool {
    !is_parked()
        && matches!(
            php("function_exists", &[Value::Str(name.into())]).map(|v| v.read().into_owned()),
            Ok(Value::Bool(true))
        )
}

/// PHP's truth of a value.
pub(crate) fn truthy(value: &Value) -> bool {
    match from_php(value) {
        Ok(PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. }) => true,
        Ok(v) => !is_empty(&v),
        Err(_) => false,
    }
}

pub(crate) fn rust_value(value: &Value) -> Result<PhpValue, UserError> {
    from_php(value).map_err(failed)
}

pub(crate) fn php_value(value: &PhpValue) -> Result<Value, UserError> {
    to_php(value).map_err(failed)
}

pub(crate) fn field(fields: &PhpValue, name: &str) -> PhpValue {
    match fields {
        PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, name)
            .cloned()
            .unwrap_or(PhpValue::Null),
        _ => PhpValue::Null,
    }
}

/// A wrapped answer (`array( $value )`) unwrapped; `None` for `null`.
pub(crate) fn wrapped(value: PhpValue) -> Option<PhpValue> {
    match value {
        PhpValue::Array(mut items) if items.len() == 1 => Some(items.remove(0).1),
        _ => None,
    }
}

/// Post facts from `post_facts()`' array, or `None`.
pub(crate) fn post_facts(value: PhpValue) -> Option<PostFacts> {
    if !matches!(value, PhpValue::Array(_)) {
        return None;
    }
    Some(PostFacts {
        id: to_php_int(&field(&value, "ID")),
        post_type: to_php_string(&field(&value, "post_type")),
        post_author: field(&value, "post_author"),
        post_status: to_php_string(&field(&value, "post_status")),
        post_parent: field(&value, "post_parent"),
    })
}

/// Post type facts from `type_facts()`' array, or `None`.
pub(crate) fn type_facts(value: PhpValue) -> Option<PostTypeFacts> {
    if !matches!(value, PhpValue::Array(_)) {
        return None;
    }
    Some(PostTypeFacts {
        map_meta_cap: !is_empty(&field(&value, "map_meta_cap")),
        cap: match field(&value, "cap") {
            PhpValue::Array(items) => items,
            _ => Vec::new(),
        },
    })
}

/// Status facts from `status_facts()`' array, or `None`.
pub(crate) fn status_facts(value: PhpValue) -> Option<StatusFacts> {
    if !matches!(value, PhpValue::Array(_)) {
        return None;
    }
    Some(StatusFacts {
        public: !is_empty(&field(&value, "public")),
        private: !is_empty(&field(&value, "private")),
    })
}

/// Block context facts from `block_context()`' array.
pub(crate) fn block_facts(value: PhpValue) -> BlockContextFacts {
    let present = |name: &str| match &value {
        PhpValue::Array(items) => speedyspec_php_serialize::semantics::get(items, name).cloned(),
        _ => None,
    };
    BlockContextFacts {
        post_id: present("post_id"),
        name: present("name"),
    }
}

/// Posts, post types and statuses, through WordPress's functions.
pub struct PhpCapabilityPosts;

impl CapabilityPosts for PhpCapabilityPosts {
    fn post(&self, post: &HookValue) -> Result<Option<PostFacts>, UserError> {
        Ok(post_facts(rust_value(&call_helper(
            "post_facts",
            std::slice::from_ref(post),
        )?)?))
    }

    fn post_status(&self, post: &HookValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(
            match rust_value(&call_helper("post_status", std::slice::from_ref(post))?)? {
                PhpValue::Bool(false) => None,
                other => Some(to_php_string(&other)),
            },
        )
    }

    fn status_object(&self, name: &[u8]) -> Result<Option<StatusFacts>, UserError> {
        Ok(status_facts(rust_value(&call_helper(
            "status_facts",
            &[string(name)],
        )?)?))
    }

    fn post_type(&self, name: &[u8]) -> Result<Option<PostTypeFacts>, UserError> {
        Ok(type_facts(rust_value(&call_helper(
            "type_facts",
            &[string(name)],
        )?)?))
    }

    fn trash_meta_status(&self, id: i64) -> Result<PhpValue, UserError> {
        rust_value(&call_helper("trash_meta_status", &[Value::Int(id)])?)
    }

    fn edit_post_cap_for_block_binding(&self, post_type: &[u8]) -> Result<PhpValue, UserError> {
        rust_value(&call_helper("block_binding_cap", &[string(post_type)])?)
    }

    fn block_editor_context(&self, context: &HookValue) -> Result<BlockContextFacts, UserError> {
        Ok(block_facts(rust_value(&call_helper(
            "block_context",
            std::slice::from_ref(context),
        )?)?))
    }

    fn meta_cap_alias(&self, cap: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        Ok(wrapped(rust_value(&call_helper(
            "meta_cap_alias",
            &[php_value(cap)?],
        )?)?))
    }
}

/// Terms and taxonomies, through WordPress's functions.
pub struct PhpCapabilityTerms;

impl CapabilityTerms for PhpCapabilityTerms {
    fn term(&self, id: i64) -> Result<Option<TermFacts>, UserError> {
        let found = rust_value(&call_helper("term_facts", &[Value::Int(id)])?)?;
        if !matches!(found, PhpValue::Array(_)) {
            return Ok(None);
        }
        Ok(Some(TermFacts {
            term_id: to_php_int(&field(&found, "term_id")),
            taxonomy: to_php_string(&field(&found, "taxonomy")),
        }))
    }

    fn taxonomy_cap(&self, taxonomy: &[u8], name: &[u8]) -> Result<Option<PhpValue>, UserError> {
        Ok(wrapped(rust_value(&call_helper(
            "taxonomy_cap",
            &[string(taxonomy), string(name)],
        )?)?))
    }
}

/// Comments, through `get_comment()`.
pub struct PhpComments;

impl Comments for PhpComments {
    fn comment_post_id(&self, id: &HookValue) -> Result<Option<PhpValue>, UserError> {
        Ok(wrapped(rust_value(&call_helper(
            "comment_post",
            std::slice::from_ref(id),
        )?)?))
    }
}

/// `get_object_subtype()` and `is_protected_meta()`.
pub struct PhpObjectMeta;

impl ObjectMeta for PhpObjectMeta {
    fn subtype(&self, object_type: &str, id: i64) -> Result<Vec<u8>, UserError> {
        let found = call_helper("subtype", &[Value::Str(object_type.into()), Value::Int(id)])?;
        Ok(to_php_string(&rust_value(&found)?))
    }

    fn is_protected(&self, key: &PhpValue, object_type: &str) -> Result<bool, UserError> {
        Ok(truthy(&call_helper(
            "is_protected",
            &[php_value(key)?, Value::Str(object_type.into())],
        )?))
    }
}

/// `wp_is_file_mod_allowed()`.
pub struct PhpFileMods;

impl FileMods for PhpFileMods {
    fn allowed(&self, context: &str) -> Result<bool, UserError> {
        Ok(truthy(&call_helper(
            "file_mod_allowed",
            &[Value::Str(context.into())],
        )?))
    }
}

/// `wp-config.php`'s constants.
pub struct PhpConstants;

impl Constants for PhpConstants {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        Ok(truthy(&call_helper(
            "constant_true",
            &[Value::Str(name.into())],
        )?))
    }

    fn is_defined(&self, name: &str) -> Result<bool, UserError> {
        Ok(truthy(&call_php("defined", &[Value::Str(name.into())])?))
    }

    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        match rust_value(&crate::keys_adapters::constant_value(name)?)? {
            PhpValue::Array(items) => match items.as_slice() {
                [(_, PhpValue::Bool(true)), (_, value)] => Ok(Some(value.clone())),
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn define(&self, name: &str, value: &PhpValue) -> Result<bool, UserError> {
        Ok(truthy(&call_helper(
            "define_constant",
            &[Value::Str(name.into()), php_value(value)?],
        )?))
    }
}

/// The site and network: `is_multisite()`, `get_current_blog_id()`, `$wpdb->get_blog_prefix()` and the blog
/// options; a single site, blog 1, without them.
pub struct PhpSites;

impl Sites for PhpSites {
    fn is_multisite(&self) -> Result<bool, UserError> {
        not_parked()?;
        Ok(exists("is_multisite") && truthy(&call_php("is_multisite", &[])?))
    }

    fn current_blog_id(&self) -> Result<u64, UserError> {
        not_parked()?;
        if !exists("get_current_blog_id") {
            return Ok(1);
        }
        Ok(to_php_int(&rust_value(&call_php("get_current_blog_id", &[])?)?).max(0) as u64)
    }

    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&rust_value(&call_helper(
            "blog_prefix",
            &[Value::Int(site as i64)],
        )?)?))
    }

    fn blog_option(
        &self,
        site: u64,
        name: &[u8],
        default: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        rust_value(&call_php(
            "get_blog_option",
            &[Value::Int(site as i64), string(name), php_value(default)?],
        )?)
    }

    fn update_blog_option(
        &self,
        site: u64,
        name: &[u8],
        value: &PhpValue,
    ) -> Result<bool, UserError> {
        Ok(truthy(&call_php(
            "update_blog_option",
            &[Value::Int(site as i64), string(name), php_value(value)?],
        )?))
    }

    fn base_prefix(&self) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&rust_value(&call_helper(
            "base_prefix",
            &[],
        )?)?))
    }

    fn switch_to_blog(&self, site: &PhpValue) -> Result<bool, UserError> {
        not_parked()?;
        if !exists("switch_to_blog") {
            return Ok(false);
        }
        Ok(truthy(&call_php("switch_to_blog", &[php_value(site)?])?))
    }

    fn restore_current_blog(&self) -> Result<bool, UserError> {
        not_parked()?;
        if !exists("restore_current_blog") {
            return Ok(false);
        }
        Ok(truthy(&call_php("restore_current_blog", &[])?))
    }

    fn site(&self, id: i64) -> Result<Option<SiteFacts>, UserError> {
        Ok(site_facts(&rust_value(&call_helper(
            "site_facts",
            &[Value::Int(id)],
        )?)?))
    }

    fn sites(&self, ids: &[i64], all: bool) -> Result<Vec<SiteFacts>, UserError> {
        let ids = Value::Array(
            ids.iter()
                .enumerate()
                .map(|(i, id)| (speedyspec_php_ext::Key::Int(i as i64), Value::Int(*id)))
                .collect(),
        );
        let found = rust_value(&call_helper("sites_facts", &[ids, Value::Bool(all)])?)?;
        Ok(match found {
            PhpValue::Array(items) => items
                .iter()
                .filter_map(|(_, site)| site_facts(site))
                .collect(),
            _ => Vec::new(),
        })
    }

    fn is_main_site(&self) -> Result<bool, UserError> {
        not_parked()?;
        if !exists("is_main_site") {
            return Ok(!self.is_multisite()? || self.current_blog_id()? == 1);
        }
        Ok(truthy(&call_php("is_main_site", &[])?))
    }

    fn current_network_id(&self) -> Result<u64, UserError> {
        not_parked()?;
        if !exists("get_current_network_id") {
            return Ok(1);
        }
        Ok(to_php_int(&rust_value(&call_php("get_current_network_id", &[])?)?).max(0) as u64)
    }

    /// ms-functions.php's `is_user_spammy( $user )`, declared only on multisite; `false` without it.
    fn is_user_spammy(&self, user: &HookValue) -> Result<bool, UserError> {
        not_parked()?;
        if !exists("is_user_spammy") {
            return Ok(false);
        }
        Ok(truthy(&call_php(
            "is_user_spammy",
            &[crate::write_adapters::live(user)?],
        )?))
    }

    /// `get_network()`'s `path`, `domain` and `cookie_domain`; `None` without it or without a network.
    fn network(&self) -> Result<Option<speedyspec_wp_users_contracts::Network>, UserError> {
        not_parked()?;
        if !exists("get_network") {
            return Ok(None);
        }
        let PhpValue::Array(items) = rust_value(&call_helper("network_facts", &[])?)? else {
            return Ok(None);
        };
        let text = |name: &str| {
            items
                .iter()
                .find(|(k, _)| *k == PhpKey::Str(name.as_bytes().to_vec()))
                .map(|(_, v)| String::from_utf8_lossy(&to_php_string(v)).into_owned())
                .unwrap_or_default()
        };
        Ok(Some(speedyspec_wp_users_contracts::Network {
            path: text("path"),
            domain: text("domain"),
            cookie_domain: text("cookie_domain"),
        }))
    }

    /// ms-load.php's `is_subdomain_install()`; `false` without it.
    fn is_subdomain_install(&self) -> Result<bool, UserError> {
        not_parked()?;
        Ok(exists("is_subdomain_install") && truthy(&call_php("is_subdomain_install", &[])?))
    }

    fn is_large_network_users(&self) -> Result<bool, UserError> {
        not_parked()?;
        Ok(exists("wp_is_large_network")
            && truthy(&call_php(
                "wp_is_large_network",
                &[Value::Str("users".into())],
            )?))
    }
}

/// A site's facts from `site_facts()`' or `sites_facts()`' array, or `None`; a field the array lacks is `null`.
pub(crate) fn site_facts(value: &PhpValue) -> Option<SiteFacts> {
    if !matches!(value, PhpValue::Array(_)) {
        return None;
    }
    Some(SiteFacts {
        id: to_php_int(&field(value, "id")),
        domain: field(value, "domain"),
        path: field(value, "path"),
        network_id: field(value, "network_id"),
        blogname: field(value, "blogname"),
        siteurl: field(value, "siteurl"),
        archived: field(value, "archived"),
        mature: field(value, "mature"),
        spam: field(value, "spam"),
        deleted: field(value, "deleted"),
    })
}

/// The users, through `wp_get_current_user()`, `get_userdata()`, `WP_User::has_cap()` and `user_can()` (WordPress's
/// until the users port's later phases make them native).
pub struct PhpUserLookup;

impl UserLookup for PhpUserLookup {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        Ok(
            match rust_value(&call_helper("user_login", &[php_value(user)?])?)? {
                PhpValue::Null => None,
                login => Some(to_php_string(&login)),
            },
        )
    }

    fn has_cap(&self, user: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        Ok(truthy(&call_helper(
            "user_has_cap",
            &[php_value(user)?, string(cap)],
        )?))
    }

    fn user_can(&self, user_id: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        Ok(truthy(&call_helper(
            "user_can",
            &[php_value(user_id)?, string(cap)],
        )?))
    }
}

/// `__()`; WordPress's English when l10n.php is not loaded.
pub struct PhpTranslator;

impl Translator for PhpTranslator {
    fn translate(&self, text: &str, context: Option<&str>) -> Result<String, UserError> {
        not_parked()?;
        let answer = match context {
            Some(context) if exists("_x") => {
                call_php("_x", &[Value::Str(text.into()), Value::Str(context.into())])?
            }
            None if exists("__") => call_php("__", &[Value::Str(text.into())])?,
            _ => return Ok(text.to_string()),
        };
        Ok(String::from_utf8_lossy(&to_php_string(&rust_value(&answer)?)).into_owned())
    }
}

/// `_doing_it_wrong()`, `_deprecated_function()` and `_deprecated_hook()`; nothing when they aren't declared.
pub struct PhpNotices;

impl Notices for PhpNotices {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        not_parked()?;
        if exists("_doing_it_wrong") {
            call_php(
                "_doing_it_wrong",
                &[function.into(), message.into(), version.into()].map(Value::Str),
            )?;
        }
        Ok(())
    }

    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        not_parked()?;
        if exists("_deprecated_function") {
            call_php(
                "_deprecated_function",
                &[function.into(), version.into(), replacement.into()].map(Value::Str),
            )?;
        }
        Ok(())
    }

    fn deprecated_hook(
        &self,
        hook: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        not_parked()?;
        if exists("_deprecated_hook") {
            call_php(
                "_deprecated_hook",
                &[hook.into(), version.into(), replacement.into()].map(Value::Str),
            )?;
        }
        Ok(())
    }

    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), UserError> {
        not_parked()?;
        if exists("_deprecated_argument") {
            call_php(
                "_deprecated_argument",
                &[function.into(), version.into(), message.into()].map(Value::Str),
            )?;
        }
        Ok(())
    }
    fn trigger_error(&self, function: &str, message: &str, level: i64) -> Result<(), UserError> {
        not_parked()?;
        if matches!(level, E_WARNING | E_NOTICE | E_DEPRECATED) {
            // An engine level (a PHP warning or deprecation the rules raise as PHP would, such as "A non-numeric
            // value encountered"): raised by the engine, as PHP raises its own. `wp_trigger_error()` passes its level
            // to `trigger_error()`, which takes only the `E_USER_*` levels.
            let message = if function.is_empty() {
                message.to_owned()
            } else {
                format!("{function}(): {message}")
            };
            return crate::keys_native::raise_engine_error(level, message);
        }
        if exists("wp_trigger_error") {
            call_php(
                "wp_trigger_error",
                &[
                    Value::Str(function.into()),
                    Value::Str(message.into()),
                    Value::Int(level),
                ],
            )?;
        }
        Ok(())
    }
}

/// PHP's `E_WARNING`, `E_NOTICE` and `E_DEPRECATED`: the engine's own levels.
const E_WARNING: i64 = 2;
const E_NOTICE: i64 = 8;
const E_DEPRECATED: i64 = 8192;

/// A hook failure's PHP exception, parked for the native function to rethrow.
pub(crate) fn park_hook(error: &HookError) {
    if let Some(exception) = error
        .payload
        .as_ref()
        .and_then(|p| p.downcast_ref::<Value>())
    {
        park(exception.clone());
    }
}

/// An options failure's PHP exception, parked for the native function to rethrow.
fn park_options(error: &OptionsError) {
    match error {
        OptionsError::Php(exception) if !matches!(exception, Value::Null) => {
            park(exception.clone())
        }
        OptionsError::Hook(hook) => park_hook(hook),
        _ => {}
    }
}

/// The Hook API with each failure's PHP exception parked (Decorator), so the rules' errors, which carry text only,
/// still rethrow the very exception.
pub(crate) struct ParkingHooks(pub(crate) Rc<dyn HookApi>);

impl ParkingHooks {
    fn kept<T>(&self, result: Result<T, HookError>) -> Result<T, HookError> {
        if let Err(e) = &result {
            park_hook(e);
        }
        result
    }
}

impl HookApi for ParkingHooks {
    fn skip_if_empty(&self, hook: &HookName, count: Count) -> Result<bool, HookError> {
        self.kept(self.0.skip_if_empty(hook, count))
    }

    fn add_filter(
        &self,
        hook: &HookName,
        callback: Callback,
        priority: &HookValue,
        accepted_args: i64,
    ) -> Result<bool, HookError> {
        self.kept(self.0.add_filter(hook, callback, priority, accepted_args))
    }

    fn has_filter(
        &self,
        hook: &HookName,
        callback: Option<&CallbackId>,
        priority: Option<i64>,
    ) -> Result<HasFilterResult, HookError> {
        self.kept(self.0.has_filter(hook, callback, priority))
    }

    fn remove_filter(
        &self,
        hook: &HookName,
        callback: CallbackId,
        priority: &HookValue,
    ) -> Result<bool, HookError> {
        self.kept(self.0.remove_filter(hook, callback, priority))
    }

    fn apply_filters(
        &self,
        hook: &HookName,
        value: HookValue,
        args: Vec<HookValue>,
    ) -> Result<HookValue, HookError> {
        self.kept(self.0.apply_filters(hook, value, args))
    }

    fn do_action(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        self.kept(self.0.do_action(hook, args))
    }

    fn do_action_ref_array(&self, hook: &HookName, args: Vec<HookValue>) -> Result<(), HookError> {
        self.kept(self.0.do_action_ref_array(hook, args))
    }

    fn do_action_deprecated(
        &self,
        hook: &HookName,
        args: Vec<HookValue>,
        version: &HookValue,
        replacement: &HookValue,
        message: &HookValue,
    ) -> Result<(), HookError> {
        self.kept(
            self.0
                .do_action_deprecated(hook, args, version, replacement, message),
        )
    }
}

/// The options API with each failure's PHP exception parked (Decorator).
pub(crate) struct ParkingOptions(pub(crate) Rc<dyn Options>);

fn kept_options<T>(result: Result<T, OptionsError>) -> Result<T, OptionsError> {
    if let Err(e) = &result {
        park_options(e);
    }
    result
}

impl Options for ParkingOptions {
    fn get_option(
        &self,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        kept_options(self.0.get_option(name, default))
    }

    fn add_option(
        &self,
        name: &str,
        value: HookValue,
        deprecated: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        kept_options(self.0.add_option(name, value, deprecated, autoload))
    }

    fn update_option(
        &self,
        name: &str,
        value: HookValue,
        autoload: HookValue,
    ) -> Result<bool, OptionsError> {
        kept_options(self.0.update_option(name, value, autoload))
    }

    fn delete_option(&self, name: &str) -> Result<bool, OptionsError> {
        kept_options(self.0.delete_option(name))
    }
}

/// The network options API with each failure's PHP exception parked (Decorator).
pub(crate) struct ParkingNetworkOptions(pub(crate) Rc<dyn NetworkOptions>);

impl NetworkOptions for ParkingNetworkOptions {
    fn get_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        default: Option<HookValue>,
    ) -> Result<HookValue, OptionsError> {
        kept_options(self.0.get_network_option(id, name, default))
    }

    fn add_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        kept_options(self.0.add_network_option(id, name, value))
    }

    fn update_network_option(
        &self,
        id: Option<u64>,
        name: &str,
        value: HookValue,
    ) -> Result<bool, OptionsError> {
        kept_options(self.0.update_network_option(id, name, value))
    }

    fn delete_network_option(&self, id: Option<u64>, name: &str) -> Result<bool, OptionsError> {
        kept_options(self.0.delete_network_option(id, name))
    }
}

/// A metadata failure's PHP exception, parked for the native function to rethrow.
fn park_meta(error: &MetadataError) {
    if let MetadataError::Hook(hook) = error {
        park_hook(hook);
    }
}

fn kept_meta<T>(result: Result<T, MetadataError>) -> Result<T, MetadataError> {
    if let Err(e) = &result {
        park_meta(e);
    }
    result
}

/// A value the rules write as meta, as it is stored: each live marker's object copied as `update_user_meta()`'s
/// native copies it ([`crate::codec::stored`]), so `maybe_serialize()` writes the object, not the marker.
fn stored(value: PhpValue) -> Result<PhpValue, MetadataError> {
    crate::codec::stored(value).map_err(|e| {
        MetadataError::Hook(match e {
            NativeError::Rethrow(exception) => HookError {
                message: "a meta value could not be copied".into(),
                payload: Some(Rc::new(exception) as Rc<dyn std::any::Any>),
            },
            NativeError::Throw { class, message } => {
                HookError::message(format!("{class}: {message}"))
            }
            NativeError::Silent => HookError::message("PHP is unwinding"),
        })
    })
}

/// The metadata API with each failure's PHP exception parked, and each value written copied as stored
/// (Decorator).
pub(crate) struct ParkingMetadata(pub(crate) Rc<dyn Metadata>);

impl Metadata for ParkingMetadata {
    fn add(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        unique: bool,
    ) -> Result<Option<MetaId>, MetadataError> {
        kept_meta(stored(value).and_then(|value| self.0.add(meta_type, object, key, value, unique)))
    }

    fn update(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: PhpValue,
        prev: Option<PhpValue>,
    ) -> Result<UpdateOutcome, MetadataError> {
        let prev = prev.map(stored).transpose();
        kept_meta(prev.and_then(|prev| self.0.update(meta_type, object, key, stored(value)?, prev)))
    }

    fn delete(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        value: Option<PhpValue>,
        delete_all: bool,
    ) -> Result<bool, MetadataError> {
        let value = value.map(stored).transpose();
        kept_meta(value.and_then(|value| self.0.delete(meta_type, object, key, value, delete_all)))
    }

    fn get(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        kept_meta(self.0.get(meta_type, object, key, single))
    }

    fn get_raw(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: Option<&MetaKey>,
        single: bool,
    ) -> Result<Option<PhpValue>, MetadataError> {
        kept_meta(self.0.get_raw(meta_type, object, key, single))
    }

    fn get_default(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
        single: bool,
    ) -> Result<PhpValue, MetadataError> {
        kept_meta(self.0.get_default(meta_type, object, key, single))
    }

    fn exists(
        &self,
        meta_type: &MetaType,
        object: ObjectId,
        key: &MetaKey,
    ) -> Result<bool, MetadataError> {
        kept_meta(self.0.exists(meta_type, object, key))
    }

    fn get_by_mid(&self, meta_type: &MetaType, mid: MetaId) -> Result<Option<Meta>, MetadataError> {
        kept_meta(self.0.get_by_mid(meta_type, mid))
    }

    fn update_by_mid(
        &self,
        meta_type: &MetaType,
        mid: MetaId,
        value: PhpValue,
        key: Option<&MetaKey>,
    ) -> Result<bool, MetadataError> {
        kept_meta(stored(value).and_then(|value| self.0.update_by_mid(meta_type, mid, value, key)))
    }

    fn delete_by_mid(&self, meta_type: &MetaType, mid: MetaId) -> Result<bool, MetadataError> {
        kept_meta(self.0.delete_by_mid(meta_type, mid))
    }

    fn update_cache(
        &self,
        meta_type: &MetaType,
        objects: &[ObjectId],
    ) -> Result<Option<PhpValue>, MetadataError> {
        kept_meta(self.0.update_cache(meta_type, objects))
    }
}

/// The role store over the options API, bound at `ROLE_STORE` (Repository; the rules' [`OptionRoleStore`]).
pub struct NativeRoleStore {
    pub(crate) options: Rc<dyn Options>,
    pub(crate) sites: Rc<dyn Sites>,
}

impl RoleStore for NativeRoleStore {
    fn load(&self, site: SiteId, key: &[u8]) -> Result<PhpValue, UserError> {
        rust_entry(|| {
            OptionRoleStore::new(self.options.as_ref(), self.sites.as_ref()).load(site, key)
        })
    }

    fn save(
        &self,
        site: SiteId,
        key: &[u8],
        roles: &PhpValue,
        autoload: Option<bool>,
    ) -> Result<(), UserError> {
        rust_entry(|| {
            OptionRoleStore::new(self.options.as_ref(), self.sites.as_ref())
                .save(site, key, roles, autoload)
        })
    }
}

/// The role definitions read from Rust, bound at `ROLES`, over whatever store is bound.
pub struct NativeRoles {
    pub(crate) store: Rc<dyn RoleStore>,
    pub(crate) sites: Rc<dyn Sites>,
}

impl Roles for NativeRoles {
    fn roles(&self, site: SiteId) -> Result<RoleSet, UserError> {
        rust_entry(|| RoleReader::new(self.store.as_ref(), self.sites.as_ref()).roles(site))
    }

    fn role(&self, site: SiteId, name: &[u8]) -> Result<Option<RoleEntry>, UserError> {
        rust_entry(|| RoleReader::new(self.store.as_ref(), self.sites.as_ref()).role(site, name))
    }
}

/// `map_meta_cap()` and `is_super_admin()` for Rust callers, bound at `CAPABILITIES`. Recursive calls stay in Rust.
pub struct NativeCapabilities;

impl Capabilities for NativeCapabilities {
    fn map_meta_cap(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        rust_entry(|| {
            let shared = crate::shared()
                .map_err(|_| UserError::Hook("the users area is not available".into()))?;
            let ports = shared.ports(None)?;
            MapMetaCap::new(ports).map(cap, user_id, args)
        })
    }

    fn is_super_admin(&self, user: &PhpValue) -> Result<bool, UserError> {
        rust_entry(|| {
            let shared = crate::shared()
                .map_err(|_| UserError::Hook("the users area is not available".into()))?;
            is_super_admin(user, &shared.ports(None)?)
        })
    }

    fn user_can(
        &self,
        user: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        let mut all = vec![user.clone(), php_value(capability)?];
        all.extend(args.iter().cloned());
        native_check(crate::user_native::user_can, &all)
    }

    fn author_can(
        &self,
        post: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        let mut all = vec![post.clone(), php_value(capability)?];
        all.extend(args.iter().cloned());
        native_check(crate::user_native::author_can, &all)
    }

    fn user_can_for_site(
        &self,
        user: &HookValue,
        site: &PhpValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        let mut all = vec![user.clone(), php_value(site)?, php_value(capability)?];
        all.extend(args.iter().cloned());
        native_check(crate::user_native::user_can_for_site, &all)
    }
}

/// A capability check for a Rust caller, through the PHP function's native: its answer's truth.
fn native_check(check: crate::native::Native, args: &[Value]) -> Result<bool, UserError> {
    rust_entry(|| {
        check(args)
            .map(|answer| truthy(&answer))
            .map_err(crate::user_adapters::native_error)
    })
}

/// A port resolved from the container on every call (Proxy), so a PHP object bound at its key in a request is the
/// port for that request; `fallback` is bound there as its default.
pub struct Resolved<P: ?Sized + 'static> {
    container: Weak<Container>,
    key: &'static str,
    fallback: Rc<P>,
}

impl<P: ?Sized + 'static> Resolved<P> {
    /// The port bound at `key`, with `fallback` bound there as its default.
    pub fn bind(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        let default = fallback.clone();
        container.bind_port::<P>(key, move |_, _| Ok(default.clone()));
        Resolved {
            container: Rc::downgrade(container),
            key,
            fallback,
        }
    }

    /// The port bound at `key`, or `fallback` while nothing is; unlike [`Resolved::bind`], binds nothing, so a
    /// composition root may bind the key before or after the area is made.
    pub fn unbound(container: &Rc<Container>, key: &'static str, fallback: Rc<P>) -> Resolved<P> {
        Resolved {
            container: Rc::downgrade(container),
            key,
            fallback,
        }
    }

    pub(crate) fn port(&self) -> Rc<P> {
        self.container
            .upgrade()
            .and_then(|c| c.make_port::<P>(self.key).ok())
            .unwrap_or_else(|| self.fallback.clone())
    }

    /// Whether the port bound at `key` is `fallback` itself, the default nothing has rebound.
    pub(crate) fn is_fallback(&self) -> bool {
        std::ptr::addr_eq(Rc::as_ptr(&self.port()), Rc::as_ptr(&self.fallback))
    }
}

impl RoleStore for Resolved<dyn RoleStore> {
    fn load(&self, site: SiteId, key: &[u8]) -> Result<PhpValue, UserError> {
        self.port().load(site, key)
    }

    fn save(
        &self,
        site: SiteId,
        key: &[u8],
        roles: &PhpValue,
        autoload: Option<bool>,
    ) -> Result<(), UserError> {
        self.port().save(site, key, roles, autoload)
    }
}

impl Roles for Resolved<dyn Roles> {
    fn roles(&self, site: SiteId) -> Result<RoleSet, UserError> {
        self.port().roles(site)
    }

    fn role(&self, site: SiteId, name: &[u8]) -> Result<Option<RoleEntry>, UserError> {
        self.port().role(site, name)
    }
}

impl Capabilities for Resolved<dyn Capabilities> {
    fn map_meta_cap(
        &self,
        cap: &PhpValue,
        user_id: &PhpValue,
        args: &[HookValue],
    ) -> Result<HookValue, UserError> {
        self.port().map_meta_cap(cap, user_id, args)
    }

    fn is_super_admin(&self, user: &PhpValue) -> Result<bool, UserError> {
        self.port().is_super_admin(user)
    }

    fn user_can(
        &self,
        user: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.port().user_can(user, capability, args)
    }

    fn author_can(
        &self,
        post: &HookValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.port().author_can(post, capability, args)
    }

    fn user_can_for_site(
        &self,
        user: &HookValue,
        site: &PhpValue,
        capability: &PhpValue,
        args: &[HookValue],
    ) -> Result<bool, UserError> {
        self.port().user_can_for_site(user, site, capability, args)
    }
}

impl CapabilityPosts for Resolved<dyn CapabilityPosts> {
    fn post(&self, post: &HookValue) -> Result<Option<PostFacts>, UserError> {
        self.port().post(post)
    }

    fn post_status(&self, post: &HookValue) -> Result<Option<Vec<u8>>, UserError> {
        self.port().post_status(post)
    }

    fn status_object(&self, name: &[u8]) -> Result<Option<StatusFacts>, UserError> {
        self.port().status_object(name)
    }

    fn post_type(&self, name: &[u8]) -> Result<Option<PostTypeFacts>, UserError> {
        self.port().post_type(name)
    }

    fn trash_meta_status(&self, id: i64) -> Result<PhpValue, UserError> {
        self.port().trash_meta_status(id)
    }

    fn edit_post_cap_for_block_binding(&self, post_type: &[u8]) -> Result<PhpValue, UserError> {
        self.port().edit_post_cap_for_block_binding(post_type)
    }

    fn block_editor_context(&self, context: &HookValue) -> Result<BlockContextFacts, UserError> {
        self.port().block_editor_context(context)
    }

    fn meta_cap_alias(&self, cap: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        self.port().meta_cap_alias(cap)
    }
}

impl CapabilityTerms for Resolved<dyn CapabilityTerms> {
    fn term(&self, id: i64) -> Result<Option<TermFacts>, UserError> {
        self.port().term(id)
    }

    fn taxonomy_cap(&self, taxonomy: &[u8], name: &[u8]) -> Result<Option<PhpValue>, UserError> {
        self.port().taxonomy_cap(taxonomy, name)
    }
}

impl Comments for Resolved<dyn Comments> {
    fn comment_post_id(&self, id: &HookValue) -> Result<Option<PhpValue>, UserError> {
        self.port().comment_post_id(id)
    }
}

impl ObjectMeta for Resolved<dyn ObjectMeta> {
    fn subtype(&self, object_type: &str, id: i64) -> Result<Vec<u8>, UserError> {
        self.port().subtype(object_type, id)
    }

    fn is_protected(&self, key: &PhpValue, object_type: &str) -> Result<bool, UserError> {
        self.port().is_protected(key, object_type)
    }
}

impl FileMods for Resolved<dyn FileMods> {
    fn allowed(&self, context: &str) -> Result<bool, UserError> {
        self.port().allowed(context)
    }
}

impl Constants for Resolved<dyn Constants> {
    fn is_true(&self, name: &str) -> Result<bool, UserError> {
        self.port().is_true(name)
    }

    fn is_defined(&self, name: &str) -> Result<bool, UserError> {
        self.port().is_defined(name)
    }

    fn value(&self, name: &str) -> Result<Option<PhpValue>, UserError> {
        self.port().value(name)
    }

    fn define(&self, name: &str, value: &PhpValue) -> Result<bool, UserError> {
        self.port().define(name, value)
    }
}

impl Sites for Resolved<dyn Sites> {
    fn is_multisite(&self) -> Result<bool, UserError> {
        self.port().is_multisite()
    }

    fn current_blog_id(&self) -> Result<u64, UserError> {
        self.port().current_blog_id()
    }

    fn blog_prefix(&self, site: u64) -> Result<Vec<u8>, UserError> {
        self.port().blog_prefix(site)
    }

    fn blog_option(
        &self,
        site: u64,
        name: &[u8],
        default: &PhpValue,
    ) -> Result<PhpValue, UserError> {
        self.port().blog_option(site, name, default)
    }

    fn update_blog_option(
        &self,
        site: u64,
        name: &[u8],
        value: &PhpValue,
    ) -> Result<bool, UserError> {
        self.port().update_blog_option(site, name, value)
    }

    fn base_prefix(&self) -> Result<Vec<u8>, UserError> {
        self.port().base_prefix()
    }

    fn switch_to_blog(&self, site: &PhpValue) -> Result<bool, UserError> {
        self.port().switch_to_blog(site)
    }

    fn restore_current_blog(&self) -> Result<bool, UserError> {
        self.port().restore_current_blog()
    }

    fn site(&self, id: i64) -> Result<Option<SiteFacts>, UserError> {
        self.port().site(id)
    }

    fn sites(&self, ids: &[i64], all: bool) -> Result<Vec<SiteFacts>, UserError> {
        self.port().sites(ids, all)
    }

    fn is_main_site(&self) -> Result<bool, UserError> {
        self.port().is_main_site()
    }

    fn is_large_network_users(&self) -> Result<bool, UserError> {
        self.port().is_large_network_users()
    }

    fn current_network_id(&self) -> Result<u64, UserError> {
        self.port().current_network_id()
    }

    fn is_user_spammy(&self, user: &HookValue) -> Result<bool, UserError> {
        self.port().is_user_spammy(user)
    }

    fn network(&self) -> Result<Option<speedyspec_wp_users_contracts::Network>, UserError> {
        self.port().network()
    }

    fn is_subdomain_install(&self) -> Result<bool, UserError> {
        self.port().is_subdomain_install()
    }
}

impl UserLookup for Resolved<dyn UserLookup> {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        self.port().user_login(user)
    }

    fn has_cap(&self, user: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        self.port().has_cap(user, cap)
    }

    fn user_can(&self, user_id: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        self.port().user_can(user_id, cap)
    }

    fn current_user_id(&self) -> Result<i64, UserError> {
        self.port().current_user_id()
    }

    fn current_user(&self) -> Result<HookValue, UserError> {
        self.port().current_user()
    }
}

impl Translator for Resolved<dyn Translator> {
    fn translate(&self, text: &str, context: Option<&str>) -> Result<String, UserError> {
        self.port().translate(text, context)
    }
}

impl Notices for Resolved<dyn Notices> {
    fn doing_it_wrong(
        &self,
        function: &str,
        message: &str,
        version: &str,
    ) -> Result<(), UserError> {
        self.port().doing_it_wrong(function, message, version)
    }

    fn deprecated_function(
        &self,
        function: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.port()
            .deprecated_function(function, version, replacement)
    }

    fn deprecated_hook(
        &self,
        hook: &str,
        version: &str,
        replacement: &str,
    ) -> Result<(), UserError> {
        self.port().deprecated_hook(hook, version, replacement)
    }

    fn deprecated_argument(
        &self,
        function: &str,
        version: &str,
        message: &str,
    ) -> Result<(), UserError> {
        self.port().deprecated_argument(function, version, message)
    }

    fn trigger_error(&self, function: &str, message: &str, level: i64) -> Result<(), UserError> {
        self.port().trigger_error(function, message, level)
    }
}

/// A key's value as PHP holds it.
pub(crate) fn key_value(key: &PhpKey) -> Value {
    match key {
        PhpKey::Int(i) => Value::Int(*i),
        PhpKey::Str(s) => string(s),
    }
}

/// The ports for one call, borrowing the area's.
impl crate::Shared {
    pub(crate) fn ports(
        &self,
        super_admins: Option<PhpValue>,
    ) -> Result<CapabilityPorts<'_>, UserError> {
        Ok(CapabilityPorts {
            hooks: &self.hooks,
            options: &self.options,
            network: &self.network,
            posts: self.posts.as_ref(),
            terms: self.terms.as_ref(),
            comments: self.comments.as_ref(),
            meta: self.meta.as_ref(),
            file_mods: self.file_mods.as_ref(),
            constants: self.constants.as_ref(),
            sites: self.sites.as_ref(),
            users: self.users.as_ref(),
            translator: self.translator.as_ref(),
            notices: self.notices.as_ref(),
            super_admins: match super_admins {
                Some(v) => Some(v),
                None => current_super_admins()?,
            },
        })
    }
}

/// The `$super_admins` global, when it is set.
pub(crate) fn current_super_admins() -> Result<Option<PhpValue>, UserError> {
    // Outside a request (no helpers declared) there is no global.
    let Ok(found) = crate::codec::helper("global_value", &[Value::Str("super_admins".into())])
    else {
        return Ok(None);
    };
    Ok(wrapped(rust_value(&found.read())?).filter(|v| !matches!(v, PhpValue::Null)))
}
