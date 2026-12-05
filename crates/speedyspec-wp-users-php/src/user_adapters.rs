//! The user ports' defaults: the PHP adapters to unported code (`PhpFormatting`, `PhpMicrotime`,
//! `PhpCacheCleaners`), pluggable.php's functions as ports (`NativeUserById`, `NativeUserByField`,
//! `NativeUserCacheWarmer`), the users read surface (`NativeUsers`), the users `map_meta_cap()` and
//! `is_super_admin()` read (`NativeUserLookup`), and [`Resolved`] for each of them.
//!
//! Each PHP adapter calls WordPress's function when it is declared and gives the neutral answer otherwise. The
//! natives' defaults reach the next pluggable through its port, as WordPress calls the function, so a PHP binding at
//! any of the keys is seen everywhere.

use speedyspec_php_ext::Value;
use speedyspec_php_serialize::PhpValue;
use speedyspec_php_serialize::semantics::{is_empty, to_php_string};
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_users::NativeUsers as RuleUsers;
use speedyspec_wp_users_contracts::{
    CacheCleaners, Formatting, Microtime, User, UserByField, UserById, UserCacheWarmer,
    UserChanges, UserError, UserField, UserId, UserLookup, UserRepository, Users,
};

use crate::adapters::{
    Resolved, call_helper, call_method, call_php, exists, not_parked, php_value, rust_entry,
    rust_value, truthy,
};
use crate::codec::string;
use crate::user_native::{cache_users_default, unavailable, user_by_default};

/// formatting.php's `sanitize_user()` and escapers; the value unchanged when they aren't declared.
pub struct PhpFormatting;

impl PhpFormatting {
    fn run(&self, function: &str, args: &[Value], value: &PhpValue) -> Result<PhpValue, UserError> {
        not_parked()?;
        if !exists(function) {
            return Ok(value.clone());
        }
        rust_value(&call_php(function, args)?)
    }
}

impl Formatting for PhpFormatting {
    fn sanitize_user(&self, name: &PhpValue, strict: bool) -> Result<PhpValue, UserError> {
        self.run(
            "sanitize_user",
            &[php_value(name)?, Value::Bool(strict)],
            name,
        )
    }

    fn esc_html(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("esc_html", &[php_value(text)?], text)
    }

    fn esc_attr(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("esc_attr", &[php_value(text)?], text)
    }

    fn esc_url(&self, url: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("esc_url", &[php_value(url)?], url)
    }

    fn esc_js(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("esc_js", &[php_value(text)?], text)
    }

    fn sanitize_title(&self, title: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("sanitize_title", &[php_value(title)?], title)
    }

    fn is_email(&self, email: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("is_email", &[php_value(email)?], email)
    }

    fn specialchars_decode(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        // ENT_QUOTES.
        self.run(
            "wp_specialchars_decode",
            &[php_value(text)?, Value::Int(3)],
            text,
        )
    }

    fn sanitize_text_field(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.run("sanitize_text_field", &[php_value(text)?], text)
    }
    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        not_parked()?;
        if !exists("wp_parse_args") {
            return Ok(match args {
                PhpValue::Array(_) => args.clone(),
                _ => PhpValue::Array(Vec::new()),
            });
        }
        rust_value(&call_php("wp_parse_args", &[php_value(args)?])?)
    }
}

/// PHP's `microtime()`, which is always declared (and which the compat runner's frozen clock answers).
pub struct PhpMicrotime;

impl Microtime for PhpMicrotime {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        Ok(to_php_string(&rust_value(&call_php("microtime", &[])?)?))
    }
}

/// `clean_post_cache()` and `clean_bookmark_cache()`; nothing cleaned when they aren't declared.
pub struct PhpCacheCleaners;

impl CacheCleaners for PhpCacheCleaners {
    fn clean_post_cache(&self, id: i64) -> Result<(), UserError> {
        not_parked()?;
        if exists("clean_post_cache") {
            call_php("clean_post_cache", &[Value::Int(id)])?;
        }
        Ok(())
    }

    fn clean_bookmark_cache(&self, id: i64) -> Result<(), UserError> {
        not_parked()?;
        if exists("clean_bookmark_cache") {
            call_php("clean_bookmark_cache", &[Value::Int(id)])?;
        }
        Ok(())
    }
}

/// `get_userdata( $user_id )`: `get_user_by( 'id', $user_id )` through the `UserByField` bound at its key.
pub struct NativeUserById;

impl UserById for NativeUserById {
    fn get_userdata(&self, user_id: &HookValue) -> Result<HookValue, UserError> {
        rust_entry(|| {
            let shared = crate::shared().map_err(|_| unavailable())?;
            shared
                .by_field
                .get_user_by(&Value::Str("id".into()), user_id)
        })
    }
}

/// `get_user_by( $field, $value )`: `WP_User::get_data_by()`, then PHP's `new WP_User()` and `->init( $data )`.
pub struct NativeUserByField;

impl UserByField for NativeUserByField {
    fn get_user_by(&self, field: &HookValue, value: &HookValue) -> Result<HookValue, UserError> {
        rust_entry(|| user_by_default(field, value))
    }
}

/// `cache_users( $user_ids )`: the user meta cache, then the uncached users' rows.
pub struct NativeUserCacheWarmer;

impl UserCacheWarmer for NativeUserCacheWarmer {
    fn cache_users(&self, ids: &HookValue) -> Result<(), UserError> {
        rust_entry(|| cache_users_default(ids))
    }
}

/// The users read surface for Rust callers, bound at `USERS`: the rules' `NativeUsers` over the area's ports.
pub struct NativeUsers;

impl Users for NativeUsers {
    fn data_by(&self, field: &PhpValue, value: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        rust_entry(|| {
            let shared = crate::shared().map_err(|_| unavailable())?;
            RuleUsers::new(shared.read_ports()).data_by(field, value)
        })
    }

    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        rust_entry(|| {
            let shared = crate::shared().map_err(|_| unavailable())?;
            RuleUsers::new(shared.read_ports()).user_by(field, value)
        })
    }
}

/// The users `map_meta_cap()` and `is_super_admin()` read, bound at `USER_LOOKUP`: users through the `UserById`
/// bound at its key, the object's own `has_cap()`, the current user through the `CurrentUserGetter` bound at its key,
/// and its id through the `CurrentUser` bound at its key.
pub struct NativeUserLookup;

impl NativeUserLookup {
    /// The user `is_super_admin()` means: the current one for a falsy value, else `get_userdata()`'s.
    fn user_of(&self, user: &PhpValue) -> Result<Value, UserError> {
        if is_empty(user) {
            return self.current_user();
        }
        let shared = crate::shared().map_err(|_| unavailable())?;
        let found = shared.by_id.get_userdata(&php_value(user)?)?;
        php_value(&rust_value(&found)?)
    }
}

impl UserLookup for NativeUserLookup {
    fn user_login(&self, user: &PhpValue) -> Result<Option<Vec<u8>>, UserError> {
        rust_entry(|| {
            let found = self.user_of(user)?;
            if !truthy(&found) || !truthy(&call_method(&found, "exists", &[])?) {
                return Ok(None);
            }
            let login = call_helper("prop", &[found, Value::Str("user_login".into())])?;
            Ok(Some(to_php_string(&rust_value(&login)?)))
        })
    }

    fn has_cap(&self, user: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        rust_entry(|| {
            let found = self.user_of(user)?;
            if !truthy(&found) {
                return Ok(false);
            }
            Ok(truthy(&call_method(&found, "has_cap", &[string(cap)])?))
        })
    }

    fn user_can(&self, user_id: &PhpValue, cap: &[u8]) -> Result<bool, UserError> {
        rust_entry(|| {
            crate::user_native::user_can(&[php_value(user_id)?, string(cap)])
                .map(|v| truthy(&v))
                .map_err(native_error)
        })
    }

    fn current_user_id(&self) -> Result<i64, UserError> {
        rust_entry(|| {
            let shared = crate::shared().map_err(|_| unavailable())?;
            shared.current.id()
        })
    }

    fn current_user(&self) -> Result<HookValue, UserError> {
        rust_entry(|| {
            let shared = crate::shared().map_err(|_| unavailable())?;
            shared.getter.wp_get_current_user()
        })
    }
}

/// A native function's failure as the users API's error: an exception it threw is parked for the caller.
pub(crate) fn native_error(error: speedyspec_php::native::NativeError) -> UserError {
    use speedyspec_php::native::NativeError;
    match error {
        NativeError::Rethrow(exception) => {
            let (class, message) = crate::adapters::describe(&exception);
            crate::adapters::park(exception);
            UserError::Thrown { class, message }
        }
        NativeError::Throw { class, message } => UserError::Thrown { class, message },
        NativeError::Silent => UserError::Thrown {
            class: "Error".into(),
            message: "an earlier users port failed".into(),
        },
    }
}

impl UserRepository for Resolved<dyn UserRepository> {
    fn engine(&self) -> String {
        self.port().engine()
    }

    fn find_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        self.port().find_by(field, value)
    }

    fn find_many(&self, ids: &[UserId]) -> Result<Vec<User>, UserError> {
        self.port().find_many(ids)
    }

    fn insert(&self, row: &UserChanges) -> Result<UserId, UserError> {
        self.port().insert(row)
    }

    fn update(&self, id: UserId, changes: &UserChanges) -> Result<(), UserError> {
        self.port().update(id, changes)
    }

    fn delete(&self, id: UserId) -> Result<bool, UserError> {
        self.port().delete(id)
    }

    fn nicename_owner(&self, nicename: &[u8], login: &[u8]) -> Result<Option<UserId>, UserError> {
        self.port().nicename_owner(nicename, login)
    }
}

impl Users for Resolved<dyn Users> {
    fn data_by(&self, field: &PhpValue, value: &PhpValue) -> Result<Option<PhpValue>, UserError> {
        self.port().data_by(field, value)
    }

    fn user_by(&self, field: UserField, value: &[u8]) -> Result<Option<User>, UserError> {
        self.port().user_by(field, value)
    }
}

impl UserById for Resolved<dyn UserById> {
    fn get_userdata(&self, user_id: &HookValue) -> Result<HookValue, UserError> {
        self.port().get_userdata(user_id)
    }
}

impl UserByField for Resolved<dyn UserByField> {
    fn get_user_by(&self, field: &HookValue, value: &HookValue) -> Result<HookValue, UserError> {
        self.port().get_user_by(field, value)
    }
}

impl UserCacheWarmer for Resolved<dyn UserCacheWarmer> {
    fn cache_users(&self, ids: &HookValue) -> Result<(), UserError> {
        self.port().cache_users(ids)
    }
}

impl Formatting for Resolved<dyn Formatting> {
    fn sanitize_user(&self, name: &PhpValue, strict: bool) -> Result<PhpValue, UserError> {
        self.port().sanitize_user(name, strict)
    }

    fn esc_html(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().esc_html(text)
    }

    fn esc_attr(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().esc_attr(text)
    }

    fn esc_url(&self, url: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().esc_url(url)
    }

    fn esc_js(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().esc_js(text)
    }

    fn sanitize_title(&self, title: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().sanitize_title(title)
    }

    fn is_email(&self, email: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().is_email(email)
    }

    fn specialchars_decode(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().specialchars_decode(text)
    }

    fn sanitize_text_field(&self, text: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().sanitize_text_field(text)
    }

    fn parse_args(&self, args: &PhpValue) -> Result<PhpValue, UserError> {
        self.port().parse_args(args)
    }
}

impl Microtime for Resolved<dyn Microtime> {
    fn microtime(&self) -> Result<Vec<u8>, UserError> {
        self.port().microtime()
    }
}

impl CacheCleaners for Resolved<dyn CacheCleaners> {
    fn clean_post_cache(&self, id: i64) -> Result<(), UserError> {
        self.port().clean_post_cache(id)
    }

    fn clean_bookmark_cache(&self, id: i64) -> Result<(), UserError> {
        self.port().clean_bookmark_cache(id)
    }
}
