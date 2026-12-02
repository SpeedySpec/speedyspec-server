//! The native functions `user.php` calls (`SpeedySpec\WpUsers\Native\…`): `WP_User`'s methods and the user read
//! functions of user.php, pluggable.php, capabilities.php and ms-functions.php (WordPress 7.2-RC2), in WordPress's
//! step order.
//!
//! The rules are the Rust ones (`speedyspec-wp-users`). These functions do what the rules leave to them:
//!
//! - every `$this->…` WordPress makes is a PHP method call on the object, from `WP_User`'s scope, so a subclass's
//!   override runs and the private `get_caps_data()` is `WP_User`'s; `$this->user_level = …` is a property write
//!   from outside, so it reaches `__set`;
//! - the object's properties, its private `site_id` and the static `$back_compat_keys` are read and written from
//!   `WP_User`'s scope (`\Closure::bind`), so a subclass's object has them too;
//! - `self::get_data_by()` is the Rust rule itself (`self::` doesn't late-bind), and `get_userdata()`,
//!   `get_user_by()` and `cache_users()` are the ports bound at their keys;
//! - user meta goes through the metadata API with meta type `user`, past `meta.php`'s argument checks;
//! - every filter and action runs through the Hook API with PHP's own values.

use speedyspec_php::native::NativeError;
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{is_empty, to_array_key, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookApi, HookValue};
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, Metadata, ObjectId, UpdateOutcome};
use speedyspec_wp_object_cache_contracts::ObjectCache;
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_users::{
    HasCapStart, UserCacheKeys, add_cap_change, add_role_change, back_compat_keys,
    cache_users as cache_users_rule, capability_site_ids, clean_user_cache as clean_rule,
    get_data_by, has_cap_finish, has_cap_start, is_spammy, level_reduction, member_key,
    new_primary, reassign_author, remove_cap_change, remove_role_change, role_caps,
    sanitize_user_field as sanitize_rule, set_role_actions, set_role_start, set_users_last_changed,
    single_site_blogs, site_entries, update_user_caches as update_caches_rule, valid_site_id,
};
use speedyspec_wp_users_contracts::{UserError, UserState, UserWriteError};

use crate::adapters::{key_value, truthy};
use crate::native::{
    Native, R, a, back, call_helper, call_method, call_php, hook_name, port_error, rust, thrown,
    word,
};
use crate::shared;

/// The parked-exception variants of the PHP calls, for the closures the rules call back through.
use crate::adapters::{call_helper as parked_helper, rust_value};

/// A hook value as PHP sees it: an object the rules hold serialized (an `OpaquePhpValue`) is built by PHP.
fn out(value: &HookValue) -> R {
    back(&rust(value)?)
}

/// A PHP list of `values`.
fn list(values: Vec<Value>) -> Value {
    Value::Array(
        values
            .into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    )
}

/// `is_numeric( $value )`, PHP 8's.
pub(crate) fn is_numeric(value: &PhpValue) -> bool {
    let bytes = match value {
        PhpValue::Int(_) | PhpValue::Float(_) => return true,
        PhpValue::Str(s) => s,
        _ => return false,
    };
    let ws = |b: &u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let Some(start) = bytes.iter().position(|b| !ws(b)) else {
        return false;
    };
    let end = bytes.iter().rposition(|b| !ws(b)).map_or(start, |e| e + 1);
    let t = &bytes[start..end];
    let mut i = usize::from(matches!(t.first(), Some(b'+' | b'-')));
    let int_digits = t[i..].iter().take_while(|b| b.is_ascii_digit()).count();
    i += int_digits;
    let mut frac_digits = 0;
    if t.get(i) == Some(&b'.') {
        frac_digits = t[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
        i += 1 + frac_digits;
    }
    if int_digits + frac_digits == 0 {
        return false;
    }
    if matches!(t.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(t.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        let exp = t[j..].iter().take_while(|b| b.is_ascii_digit()).count();
        if exp == 0 {
            return false;
        }
        i = j + exp;
    }
    i == t.len()
}

/// `(int) $value`: an object is `1`, an array `1` when it has elements.
pub(crate) fn int_of(value: &PhpValue) -> i64 {
    match value {
        PhpValue::Object { .. } | PhpValue::Custom { .. } | PhpValue::Enum { .. } => 1,
        PhpValue::Array(items) => i64::from(!items.is_empty()),
        other => to_php_int(other),
    }
}

/// `is_object( $value )`.
fn is_object(value: &Value) -> bool {
    speedyspec_php::object_id(value).is_some()
}

/// `$value instanceof $class`.
fn instance_of(value: &Value, class: &str) -> Result<bool, NativeError> {
    if !is_object(value) {
        return Ok(false);
    }
    Ok(truthy(&call_php("is_a", &[value.clone(), word(class)])?))
}

/// `$object->$name` from outside the object (a magic property reaches `__get`).
fn prop(object: &Value, name: &str) -> R {
    call_helper("prop", &[object.clone(), word(name)])
}

// ----- WP_User's properties, from its scope.

/// A `WP_User`'s properties, read from `WP_User`'s scope (its private `site_id` too).
fn user_state(this: &Value) -> Result<UserState, NativeError> {
    match rust(&call_helper("user_props", std::slice::from_ref(this))?)? {
        PhpValue::Array(props) => Ok(UserState::from_properties(props)),
        _ => Ok(UserState::default()),
    }
}

/// `$this->$name`, from `WP_User`'s scope.
fn field(this: &Value, name: &str) -> R {
    call_helper("user_field", &[this.clone(), word(name)])
}

/// `$this->$name = $value` for each pair, in order, from `WP_User`'s scope.
fn assign(this: &Value, props: Vec<(&str, Value)>) -> Result<(), NativeError> {
    let props = Value::Array(
        props
            .into_iter()
            .map(|(k, v)| (Key::Str(k.into()), v))
            .collect(),
    );
    call_helper("user_assign", &[this.clone(), props]).map(|_| ())
}

/// `$this->$method( ...$args )` from `WP_User`'s scope: an override runs, and a private method is `WP_User`'s.
fn this_call(this: &Value, method: &str, args: Vec<Value>) -> R {
    call_helper("user_call", &[this.clone(), word(method), list(args)])
}

/// `self::$back_compat_keys[ $key ]` when it is set.
fn mapped_key(key: &PhpValue) -> Result<Option<PhpValue>, NativeError> {
    let PhpValue::Array(map) = rust(&call_helper("back_compat_keys", &[])?)? else {
        return Ok(None);
    };
    let Some(key) = to_array_key(key) else {
        return Ok(None);
    };
    Ok(map
        .into_iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| v)
        .filter(|v| !matches!(v, PhpValue::Null)))
}

/// `_deprecated_argument( 'WP_User->id', '2.1.0', … )`, as each magic method raises it for `id`.
fn id_notice() -> Result<(), NativeError> {
    let shared = shared()?;
    let message = shared
        .translator
        .translate("Use %s instead.", None)
        .map_err(port_error)?
        .replacen("%s", "<code>WP_User->ID</code>", 1);
    shared
        .notices
        .deprecated_argument("WP_User->id", "2.1.0", &message)
        .map_err(port_error)
}

fn is_id_key(key: &PhpValue) -> bool {
    matches!(key, PhpValue::Str(s) if s == b"id")
}

// ----- user meta, as meta.php checks its arguments.

fn user_meta() -> MetaType {
    MetaType::new("user").expect("user is a meta type")
}

fn meta_error(e: speedyspec_wp_meta_contracts::MetadataError) -> NativeError {
    port_error(UserError::Hook(e.to_string()))
}

/// `$object_id` past `! is_numeric()`, `absint()` and `! $object_id`.
fn meta_object(id: &PhpValue) -> Option<ObjectId> {
    if !is_numeric(id) {
        return None;
    }
    Some(ObjectId(to_php_int(id).unsigned_abs())).filter(|o| o.0 != 0)
}

fn meta_key(key: &PhpValue) -> MetaKey {
    MetaKey::new(to_php_string(key))
}

/// `add_user_meta( $user_id, $meta_key, $meta_value, $unique )`.
fn meta_add(user_id: &Value, key: &Value, value: &Value, unique: bool) -> R {
    let key = rust(key)?;
    let (true, Some(object)) = (!is_empty(&key), meta_object(&rust(user_id)?)) else {
        return Ok(Value::Bool(false));
    };
    let value = crate::codec::copied(value).map_err(thrown)?;
    let shared = shared()?;
    match shared
        .metadata
        .add(&user_meta(), object, &meta_key(&key), value, unique)
        .map_err(meta_error)?
    {
        Some(mid) => Ok(Value::Int(i64::try_from(mid.0).unwrap_or(i64::MAX))),
        None => Ok(Value::Bool(false)),
    }
}

/// `update_user_meta( $user_id, $meta_key, $meta_value, $prev_value )`.
fn meta_update(user_id: &Value, key: &Value, value: &Value, prev: &Value) -> R {
    let key = rust(key)?;
    let (true, Some(object)) = (!is_empty(&key), meta_object(&rust(user_id)?)) else {
        return Ok(Value::Bool(false));
    };
    let value = crate::codec::copied(value).map_err(thrown)?;
    let prev = crate::codec::copied(prev).map_err(thrown)?;
    let shared = shared()?;
    Ok(
        match shared
            .metadata
            .update(&user_meta(), object, &meta_key(&key), value, Some(prev))
            .map_err(meta_error)?
        {
            UpdateOutcome::Updated => Value::Bool(true),
            UpdateOutcome::Added(mid) => Value::Int(i64::try_from(mid.0).unwrap_or(i64::MAX)),
            UpdateOutcome::Unchanged | UpdateOutcome::Failed => Value::Bool(false),
        },
    )
}

/// `delete_user_meta( $user_id, $meta_key, $meta_value )`.
fn meta_delete(user_id: &Value, key: &Value, value: &Value) -> R {
    let key = rust(key)?;
    let (true, Some(object)) = (!is_empty(&key), meta_object(&rust(user_id)?)) else {
        return Ok(Value::Bool(false));
    };
    let value = crate::codec::copied(value).map_err(thrown)?;
    let shared = shared()?;
    Ok(Value::Bool(
        shared
            .metadata
            .delete(&user_meta(), object, &meta_key(&key), Some(value), false)
            .map_err(meta_error)?,
    ))
}

/// `get_user_meta( $user_id, $key, $single )`: a falsy key reads every key.
fn meta_get(user_id: &Value, key: &Value, single: bool) -> R {
    let Some(object) = meta_object(&rust(user_id)?) else {
        return Ok(Value::Bool(false));
    };
    let key = rust(key)?;
    let key = (!is_empty(&key)).then(|| meta_key(&key));
    let shared = shared()?;
    back(
        &shared
            .metadata
            .get(&user_meta(), object, key.as_ref(), single)
            .map_err(meta_error)?,
    )
}

/// `metadata_exists( 'user', $user_id, $key )`.
fn meta_exists(user_id: &PhpValue, key: &PhpValue) -> Result<bool, NativeError> {
    let Some(object) = meta_object(user_id) else {
        return Ok(false);
    };
    let shared = shared()?;
    shared
        .metadata
        .exists(&user_meta(), object, &meta_key(key))
        .map_err(meta_error)
}

/// `$wpdb->get_blog_prefix()`: the current site's prefix.
fn current_prefix() -> Result<Vec<u8>, NativeError> {
    let shared = shared()?;
    let site = shared.sites.current_blog_id().map_err(port_error)?;
    shared.sites.blog_prefix(site).map_err(port_error)
}

fn bytes_value(bytes: Vec<u8>) -> Value {
    crate::codec::string(&bytes)
}

fn do_action(name: &str, args: Vec<Value>) -> Result<(), NativeError> {
    let shared = shared()?;
    let hooks: &dyn HookApi = &shared.hooks;
    hooks
        .do_action(&hook_name(name), args)
        .map_err(|e| port_error(UserError::Hook(e.to_string())))
}

fn apply_filters(name: &[u8], value: Value, args: Vec<Value>) -> R {
    let shared = shared()?;
    let hooks: &dyn HookApi = &shared.hooks;
    let name = speedyspec_wp_hooks_contracts::HookName::from(bytes_value(name.to_vec()));
    hooks
        .apply_filters(&name, value, args)
        .map_err(|e| port_error(UserError::Hook(e.to_string())))
}

// ----- WP_User (class-wp-user.php).

/// `WP_User::__construct( $id, $name, $site_id )` (L114-L170).
fn user_construct(args: &[Value]) -> R {
    let (this, id, name, site_id) = (a(args, 0), a(args, 1), a(args, 2), a(args, 3));
    if matches!(call_helper("back_compat_keys", &[])?, Value::Null) {
        let prefix = to_php_string(&rust(&call_helper("wpdb_prefix", &[])?)?);
        let keys = back(&PhpValue::Array(back_compat_keys(&prefix)))?;
        call_helper("set_back_compat_keys", &[keys])?;
    }
    if instance_of(&id, "WP_User")? {
        let data = prop(&id, "data")?;
        this_call(&this, "init", vec![data, site_id])?;
        return Ok(Value::Null);
    } else if is_object(&id) {
        this_call(&this, "init", vec![id, site_id])?;
        return Ok(Value::Null);
    }
    let (mut id_value, mut name_value) = (rust(&id)?, rust(&name)?);
    if !is_empty(&id_value) && !is_numeric(&id_value) {
        name_value = id_value;
        id_value = PhpValue::Int(0);
    }
    let shared = shared()?;
    let ports = shared.read_ports();
    let data = if is_empty(&id_value) {
        get_data_by(&PhpValue::Str(b"login".to_vec()), &name_value, &ports)
    } else {
        get_data_by(&PhpValue::Str(b"id".to_vec()), &id_value, &ports)
    }
    .map_err(port_error)?;
    match data {
        Some(data) if truthy(&data) => {
            this_call(&this, "init", vec![out(&data)?, site_id])?;
        }
        _ => assign(&this, vec![("data", call_helper("std_object", &[])?)])?,
    }
    Ok(Value::Null)
}

/// `WP_User::init( $data, $site_id )` (L180-L189): `ID` is set on a data object that lacks it, which changes the
/// caller's object.
fn user_init(args: &[Value]) -> R {
    let (this, data, site_id) = (a(args, 0), a(args, 1), a(args, 2));
    call_helper("ensure_id", std::slice::from_ref(&data))?;
    let id = int_of(&rust(&prop(&data, "ID")?)?);
    assign(&this, vec![("data", data), ("ID", Value::Int(id))])?;
    this_call(&this, "for_site", vec![site_id])?;
    Ok(Value::Null)
}

/// `WP_User::get_data_by( $field, $value )` (L205-L274): the rule itself.
fn user_get_data_by(args: &[Value]) -> R {
    let shared = shared()?;
    let found = get_data_by(
        &rust(&a(args, 0))?,
        &rust(&a(args, 1))?,
        &shared.read_ports(),
    )
    .map_err(port_error)?;
    match found {
        Some(data) => out(&data),
        None => Ok(Value::Bool(false)),
    }
}

/// `WP_User::__isset( $key )` (L285-L309).
fn user_isset(args: &[Value]) -> R {
    let this = a(args, 0);
    let mut key = rust(&a(args, 1))?;
    if is_id_key(&key) {
        id_notice()?;
        key = PhpValue::Str(b"ID".to_vec());
    }
    if truthy(&call_helper("data_isset", &[this.clone(), back(&key)?])?) {
        return Ok(Value::Bool(true));
    }
    if let Some(mapped) = mapped_key(&key)? {
        key = mapped;
    }
    let id = rust(&field(&this, "ID")?)?;
    Ok(Value::Bool(meta_exists(&id, &key)?))
}

/// `WP_User::__get( $key )` (L319-L346).
fn user_get_magic(args: &[Value]) -> R {
    let this = a(args, 0);
    let mut key = rust(&a(args, 1))?;
    if is_id_key(&key) {
        id_notice()?;
        return field(&this, "ID");
    }
    let id = field(&this, "ID")?;
    let value = if truthy(&call_helper("data_isset", &[this.clone(), back(&key)?])?) {
        call_helper("data_get", &[this.clone(), back(&key)?])?
    } else {
        if let Some(mapped) = mapped_key(&key)? {
            key = mapped;
        }
        meta_get(&id, &back(&key)?, true)?
    };
    let filter = rust(&field(&this, "filter")?)?;
    if is_empty(&filter) {
        return Ok(value);
    }
    let shared = shared()?;
    let sanitized = sanitize_rule(&key, value, &rust(&id)?, &filter, &shared.read_ports())
        .map_err(port_error)?;
    out(&sanitized)
}

/// `WP_User::__set( $key, $value )` (L356-L373): into `data`, except the deprecated `id`.
fn user_set_magic(args: &[Value]) -> R {
    let (this, key, value) = (a(args, 0), a(args, 1), a(args, 2));
    if is_id_key(&rust(&key)?) {
        id_notice()?;
        assign(&this, vec![("ID", Value::Int(int_of(&rust(&value)?)))])?;
        return Ok(Value::Null);
    }
    call_helper("data_set", &[this, key, value])?;
    Ok(Value::Null)
}

/// `WP_User::__unset( $key )` (L382-L403): from `data`, and from the request's back-compat map.
fn user_unset_magic(args: &[Value]) -> R {
    let (this, key) = (a(args, 0), a(args, 1));
    let name = rust(&key)?;
    if is_id_key(&name) {
        id_notice()?;
    }
    if truthy(&call_helper("data_isset", &[this.clone(), key.clone()])?) {
        call_helper("data_unset", &[this, key.clone()])?;
    }
    if mapped_key(&name)?.is_some() {
        call_helper("unset_back_compat_key", &[key])?;
    }
    Ok(Value::Null)
}

/// `WP_User::exists()`.
fn user_exists(args: &[Value]) -> R {
    Ok(Value::Bool(!is_empty(&rust(&field(&a(args, 0), "ID")?)?)))
}

/// `WP_User::get( $key )`: `$this->__get( $key )`.
fn user_get(args: &[Value]) -> R {
    this_call(&a(args, 0), "__get", vec![a(args, 1)])
}

/// `WP_User::has_prop( $key )`: `$this->__isset( $key )`.
fn user_has_prop(args: &[Value]) -> R {
    this_call(&a(args, 0), "__isset", vec![a(args, 1)])
}

/// `WP_User::to_array()`: `get_object_vars( $this->data )`.
fn user_to_array(args: &[Value]) -> R {
    call_php("get_object_vars", &[field(&a(args, 0), "data")?])
}

/// `WP_User::__call( $name, $arguments )`: only `_init_caps`, which is protected.
fn user_call_magic(args: &[Value]) -> R {
    if !matches!(a(args, 1), Value::Str(ref name) if name == "_init_caps") {
        return Ok(Value::Bool(false));
    }
    let arguments = match a(args, 2) {
        Value::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    this_call(&a(args, 0), "_init_caps", arguments)
}

/// `WP_User::_init_caps( $cap_key )` (L478-L494).
fn user_init_caps(args: &[Value]) -> R {
    let (this, cap_key) = (a(args, 0), a(args, 1));
    let shared = shared()?;
    shared
        .notices
        .deprecated_function("WP_User::_init_caps", "4.9.0", "WP_User::for_site()")
        .map_err(port_error)?;
    let cap_key = if is_empty(&rust(&cap_key)?) {
        let site = to_php_int(&user_state(&this)?.site_id).max(0) as u64;
        let mut key = shared.sites.blog_prefix(site).map_err(port_error)?;
        key.extend_from_slice(b"capabilities");
        bytes_value(key)
    } else {
        cap_key
    };
    assign(&this, vec![("cap_key", cap_key)])?;
    let caps = this_call(&this, "get_caps_data", Vec::new())?;
    assign(&this, vec![("caps", caps)])?;
    this_call(&this, "get_role_caps", Vec::new())?;
    Ok(Value::Null)
}

/// `WP_User::get_role_caps()` (L509-L548): switches only when `get_current_blog_id() !== $this->site_id`, and asks
/// `wp_roles()`' object for each role.
fn user_get_role_caps(args: &[Value]) -> R {
    let this = a(args, 0);
    let mut state = user_state(&this)?;
    let shared = shared()?;
    let current = shared.sites.current_blog_id().map_err(port_error)?;
    let switch = shared.sites.is_multisite().map_err(port_error)?
        && state.site_id != PhpValue::Int(current as i64);
    if switch {
        shared
            .sites
            .switch_to_blog(to_php_int(&state.site_id))
            .map_err(port_error)?;
    }
    let roles = call_php("wp_roles", &[])?;
    let caps_is_array = matches!(state.caps, PhpValue::Array(_));
    let mut is_role = |key: &PhpKey| -> Result<bool, UserError> {
        Ok(truthy(&crate::adapters::call_method(
            &roles,
            "is_role",
            &[key_value(key)],
        )?))
    };
    let mut role_capabilities = |role: &PhpValue| -> Result<Option<PhpValue>, UserError> {
        let object =
            crate::adapters::call_method(&roles, "get_role", &[crate::adapters::php_value(role)?])?;
        if !is_object(&object) {
            return Ok(None);
        }
        rust_value(&parked_helper(
            "prop",
            &[object, Value::Str("capabilities".into())],
        )?)
        .map(Some)
    };
    let allcaps =
        role_caps(&mut state, &mut is_role, &mut role_capabilities).map_err(port_error)?;
    let mut props = Vec::new();
    if caps_is_array {
        props.push(("roles", back(&state.roles)?));
    }
    props.push(("allcaps", back(&allcaps)?));
    assign(&this, props)?;
    if switch {
        shared.sites.restore_current_blog().map_err(port_error)?;
    }
    field(&this, "allcaps")
}

/// Writes `$this->caps` under `$this->cap_key` (`update_user_meta()`), then `get_role_caps()` and
/// `update_user_level_from_caps()` on the object.
fn caps_written(this: &Value, level: bool) -> Result<(), NativeError> {
    meta_update(
        &field(this, "ID")?,
        &field(this, "cap_key")?,
        &field(this, "caps")?,
        &Value::Str(String::new()),
    )?;
    this_call(this, "get_role_caps", Vec::new())?;
    if level {
        this_call(this, "update_user_level_from_caps", Vec::new())?;
    }
    Ok(())
}

/// `WP_User::add_role( $role )` (L567-L593).
fn user_add_role(args: &[Value]) -> R {
    let (this, role) = (a(args, 0), a(args, 1));
    let mut state = user_state(&this)?;
    if !add_role_change(&mut state, &rust(&role)?) {
        return Ok(Value::Null);
    }
    assign(&this, vec![("caps", back(&state.caps)?)])?;
    caps_written(&this, true)?;
    do_action("add_user_role", vec![field(&this, "ID")?, role])?;
    Ok(Value::Null)
}

/// `WP_User::remove_role( $role )` (L603-L623).
fn user_remove_role(args: &[Value]) -> R {
    let (this, role) = (a(args, 0), a(args, 1));
    let mut state = user_state(&this)?;
    if !remove_role_change(&mut state, &rust(&role)?) {
        return Ok(Value::Null);
    }
    assign(&this, vec![("caps", back(&state.caps)?)])?;
    caps_written(&this, true)?;
    do_action("remove_user_role", vec![field(&this, "ID")?, role])?;
    Ok(Value::Null)
}

/// `WP_User::set_role( $role )` (L634-L684).
fn user_set_role(args: &[Value]) -> R {
    let (this, role) = (a(args, 0), a(args, 1));
    let role_value = rust(&role)?;
    let mut state = user_state(&this)?;
    let Some(old_roles) = set_role_start(&mut state, &role_value) else {
        return Ok(Value::Null);
    };
    assign(
        &this,
        vec![("caps", back(&state.caps)?), ("roles", back(&state.roles)?)],
    )?;
    caps_written(&this, true)?;
    let actions = set_role_actions(&old_roles, &role_value);
    for old in &actions.removed {
        do_action("remove_user_role", vec![field(&this, "ID")?, back(old)?])?;
    }
    if actions.added {
        do_action("add_user_role", vec![field(&this, "ID")?, role.clone()])?;
    }
    do_action(
        "set_user_role",
        vec![field(&this, "ID")?, role, back(&old_roles)?],
    )?;
    Ok(Value::Null)
}

/// `WP_User::level_reduction( $max, $item )` (L688-L696).
fn user_level_reduction(args: &[Value]) -> R {
    back(&level_reduction(&rust(&a(args, 1))?, &rust(&a(args, 2))?))
}

/// `WP_User::update_user_level_from_caps()` (L708-L712): `array_reduce()` over the object's `level_reduction()`,
/// written through `__set`, then stored as read back through `__get`.
fn user_update_level(args: &[Value]) -> R {
    let this = a(args, 0);
    let keys = call_php("array_keys", &[field(&this, "allcaps")?])?;
    let callback = list(vec![this.clone(), word("level_reduction")]);
    let level = call_php("array_reduce", &[keys, callback, Value::Int(0)])?;
    call_helper("set_prop", &[this.clone(), word("user_level"), level])?;
    let mut key = current_prefix()?;
    key.extend_from_slice(b"user_level");
    meta_update(
        &field(&this, "ID")?,
        &bytes_value(key),
        &prop(&this, "user_level")?,
        &Value::Str(String::new()),
    )?;
    Ok(Value::Null)
}

/// `WP_User::add_cap( $cap, $grant )` (L725-L731).
fn user_add_cap(args: &[Value]) -> R {
    let (this, cap, grant) = (a(args, 0), a(args, 1), a(args, 2));
    let mut state = user_state(&this)?;
    add_cap_change(&mut state, &rust(&cap)?, rust(&grant)?);
    assign(&this, vec![("caps", back(&state.caps)?)])?;
    caps_written(&this, true)?;
    Ok(Value::Null)
}

/// `WP_User::remove_cap( $cap )` (L740-L748).
fn user_remove_cap(args: &[Value]) -> R {
    let (this, cap) = (a(args, 0), a(args, 1));
    let mut state = user_state(&this)?;
    if !remove_cap_change(&mut state, &rust(&cap)?) {
        return Ok(Value::Null);
    }
    assign(&this, vec![("caps", back(&state.caps)?)])?;
    caps_written(&this, true)?;
    Ok(Value::Null)
}

/// `WP_User::remove_all_caps()` (L757-L764).
fn user_remove_all_caps(args: &[Value]) -> R {
    let this = a(args, 0);
    assign(&this, vec![("caps", Value::Array(Vec::new()))])?;
    let empty = Value::Str(String::new());
    meta_delete(&field(&this, "ID")?, &field(&this, "cap_key")?, &empty)?;
    let mut key = current_prefix()?;
    key.extend_from_slice(b"user_level");
    meta_delete(&field(&this, "ID")?, &bytes_value(key), &empty)?;
    this_call(&this, "get_role_caps", Vec::new())?;
    Ok(Value::Null)
}

/// `WP_User::has_cap( $cap, ...$args )` (L793-L840): the numeric-cap notice, PHP's `map_meta_cap()`, the
/// multisite super admin, then `user_has_cap` over the object's live `allcaps`.
fn user_has_cap(args: &[Value]) -> R {
    let this = a(args, 0);
    let mut cap = a(args, 1);
    let rest: Vec<Value> = args.iter().skip(2).map(|v| v.read().into_owned()).collect();
    let shared = shared()?;
    if is_numeric(&rust(&cap)?) {
        let message = shared
            .translator
            .translate(
                "Usage of user levels is deprecated. Use capabilities instead.",
                None,
            )
            .map_err(port_error)?;
        shared
            .notices
            .deprecated_argument("has_cap", "2.0.0", &message)
            .map_err(port_error)?;
        cap = this_call(&this, "translate_level_to_cap", vec![cap])?;
    }
    let id = field(&this, "ID")?;
    let mut mapping = vec![cap.clone(), id.clone()];
    mapping.extend(rest.iter().cloned());
    let caps = call_php("map_meta_cap", &mapping)?;
    let super_admin = shared.sites.is_multisite().map_err(port_error)?
        && truthy(&call_php("is_super_admin", std::slice::from_ref(&id))?);
    let mapped = rust(&caps)?;
    match has_cap_start(
        mapped.clone(),
        &rust(&cap)?,
        to_php_int(&rust(&id)?),
        &rest,
        super_admin,
    )
    .map_err(port_error)?
    {
        HasCapStart::Answer(answer) => Ok(Value::Bool(answer)),
        HasCapStart::Filter { .. } => {
            let filtered = apply_filters(
                b"user_has_cap",
                field(&this, "allcaps")?,
                vec![caps, list(mapping), this],
            )?;
            Ok(Value::Bool(has_cap_finish(rust(&filtered)?, &mapped)))
        }
    }
}

/// `WP_User::translate_level_to_cap( $level )`: `'level_' . $level`.
fn user_translate_level(args: &[Value]) -> R {
    let mut text = b"level_".to_vec();
    text.extend(to_php_string(&rust(&a(args, 1))?));
    Ok(bytes_value(text))
}

/// `WP_User::for_blog( $blog_id )` (L870-L874).
fn user_for_blog(args: &[Value]) -> R {
    let this = a(args, 0);
    shared()?
        .notices
        .deprecated_function("WP_User::for_blog", "4.9.0", "WP_User::for_site()")
        .map_err(port_error)?;
    this_call(&this, "for_site", vec![a(args, 1)])?;
    Ok(Value::Null)
}

/// `WP_User::for_site( $site_id )` (L885-L901).
fn user_for_site(args: &[Value]) -> R {
    let this = a(args, 0);
    let site_id = rust(&a(args, 1))?;
    let shared = shared()?;
    let site = if is_empty(&site_id) {
        shared.sites.current_blog_id().map_err(port_error)? as i64
    } else {
        int_of(&site_id).unsigned_abs() as i64
    };
    assign(&this, vec![("site_id", Value::Int(site))])?;
    let mut cap_key = shared
        .sites
        .blog_prefix(site.max(0) as u64)
        .map_err(port_error)?;
    cap_key.extend_from_slice(b"capabilities");
    assign(&this, vec![("cap_key", bytes_value(cap_key))])?;
    let caps = this_call(&this, "get_caps_data", Vec::new())?;
    assign(&this, vec![("caps", caps)])?;
    this_call(&this, "get_role_caps", Vec::new())?;
    Ok(Value::Null)
}

/// `WP_User::get_site_id()`.
fn user_get_site_id(args: &[Value]) -> R {
    field(&a(args, 0), "site_id")
}

/// `WP_User::get_caps_data()` (L921-L929): the stored caps, or `array()` when they aren't an array.
fn user_get_caps_data(args: &[Value]) -> R {
    let this = a(args, 0);
    let caps = meta_get(&field(&this, "ID")?, &field(&this, "cap_key")?, true)?;
    Ok(match caps {
        Value::Array(_) => caps,
        _ => Value::Array(Vec::new()),
    })
}

// ----- user.php.

/// `get_user_option( $option, $user, $deprecated )` (user.php L755-L792).
fn get_user_option(args: &[Value]) -> R {
    let (option, mut user, deprecated) = (a(args, 0), a(args, 1), a(args, 2));
    let shared = shared()?;
    if !is_empty(&rust(&deprecated)?) {
        shared
            .notices
            .deprecated_argument("get_user_option", "3.0.0", "")
            .map_err(port_error)?;
    }
    if is_empty(&rust(&user)?) {
        user = Value::Int(shared.users.current_user_id().map_err(port_error)?);
    }
    let user = out(&shared.by_id.get_userdata(&user).map_err(port_error)?)?;
    if !truthy(&user) {
        return Ok(Value::Bool(false));
    }
    let option_name = to_php_string(&rust(&option)?);
    let mut local = current_prefix()?;
    local.extend_from_slice(&option_name);
    let local = bytes_value(local);
    let result = if truthy(&call_method(
        &user,
        "has_prop",
        std::slice::from_ref(&local),
    )?) {
        call_method(&user, "get", &[local])?
    } else if truthy(&call_method(
        &user,
        "has_prop",
        std::slice::from_ref(&option),
    )?) {
        call_method(&user, "get", std::slice::from_ref(&option))?
    } else {
        Value::Bool(false)
    };
    let mut hook = b"get_user_option_".to_vec();
    hook.extend_from_slice(&option_name);
    apply_filters(&hook, result, vec![option, user])
}

/// `$option_name`, prefixed with the current site's prefix unless `$is_global`.
fn option_key(name: &Value, global: &Value) -> R {
    if truthy(global) {
        return Ok(name.clone());
    }
    let mut key = current_prefix()?;
    key.extend(to_php_string(&rust(name)?));
    Ok(bytes_value(key))
}

/// `update_user_option( $user_id, $option_name, $newvalue, $is_global )`.
fn update_user_option(args: &[Value]) -> R {
    let key = option_key(&a(args, 1), &a(args, 3))?;
    meta_update(&a(args, 0), &key, &a(args, 2), &Value::Str(String::new()))
}

/// `delete_user_option( $user_id, $option_name, $is_global )`.
fn delete_user_option(args: &[Value]) -> R {
    let key = option_key(&a(args, 1), &a(args, 2))?;
    meta_delete(&a(args, 0), &key, &Value::Str(String::new()))
}

/// `get_user( $user_id )`: `get_user_by( 'id', $user_id )`.
fn get_user(args: &[Value]) -> R {
    let shared = shared()?;
    out(&shared
        .by_field
        .get_user_by(&word("id"), &a(args, 0))
        .map_err(port_error)?)
}

/// `get_blogs_of_user( $user_id, $all )` (user.php L1051-L1166).
pub(crate) fn blogs_of_user(user_id: &Value, all: &Value) -> R {
    let id = int_of(&rust(user_id)?);
    if id == 0 {
        return Ok(Value::Array(Vec::new()));
    }
    let short = apply_filters(
        b"pre_get_blogs_of_user",
        Value::Null,
        vec![Value::Int(id), all.clone()],
    )?;
    if !matches!(short, Value::Null) {
        return Ok(short);
    }
    let keys = meta_get(&Value::Int(id), &Value::Str(String::new()), false)?;
    let keys = rust(&keys)?;
    if is_empty(&keys) {
        return Ok(Value::Array(Vec::new()));
    }
    let shared = shared()?;
    let sites = if !shared.sites.is_multisite().map_err(port_error)? {
        let site = shared.sites.current_blog_id().map_err(port_error)? as i64;
        let options: &dyn Options = &shared.options;
        let option = |name: &str| -> Result<PhpValue, NativeError> {
            let value = options
                .get_option(name, None)
                .map_err(|e| port_error(UserError::Options(e.to_string())))?;
            rust(&value)
        };
        let blogname = option("blogname")?;
        let siteurl = option("siteurl")?;
        // A single site's answer is returned before the `get_blogs_of_user` filter (L1097).
        return back(&single_site_blogs(site, blogname, siteurl));
    } else {
        let names: Vec<PhpKey> = match &keys {
            PhpValue::Array(items) => items.iter().map(|(k, _)| k.clone()).collect(),
            _ => Vec::new(),
        };
        let base = shared.sites.base_prefix().map_err(port_error)?;
        let defined = shared
            .constants
            .is_defined("MULTISITE")
            .map_err(port_error)?;
        let ids = capability_site_ids(&names, &base, defined);
        if ids.is_empty() {
            PhpValue::Array(Vec::new())
        } else {
            let facts = shared.sites.sites(&ids, truthy(all)).map_err(port_error)?;
            site_entries(&facts)
        }
    };
    let sites = back(&sites)?;
    apply_filters(
        b"get_blogs_of_user",
        sites,
        vec![Value::Int(id), all.clone()],
    )
}

/// `get_blogs_of_user( $user_id, $all )`.
fn get_blogs_of_user(args: &[Value]) -> R {
    blogs_of_user(&a(args, 0), &a(args, 1))
}

/// `is_user_member_of_blog( $user_id, $blog_id )` (user.php L1180-L1240).
fn is_user_member_of_blog(args: &[Value]) -> R {
    let shared = shared()?;
    let mut user_id = int_of(&rust(&a(args, 0))?);
    let mut blog_id = int_of(&rust(&a(args, 1))?);
    if user_id == 0 {
        user_id = shared.users.current_user_id().map_err(port_error)?;
    }
    if user_id == 0 {
        return Ok(Value::Bool(false));
    }
    let user = out(&shared
        .by_id
        .get_userdata(&Value::Int(user_id))
        .map_err(port_error)?)?;
    if !instance_of(&user, "WP_User")? {
        return Ok(Value::Bool(false));
    }
    if !shared.sites.is_multisite().map_err(port_error)? {
        return Ok(Value::Bool(true));
    }
    if blog_id == 0 {
        blog_id = shared.sites.current_blog_id().map_err(port_error)? as i64;
    }
    let live = shared
        .sites
        .site(blog_id)
        .map_err(port_error)?
        .filter(|blog| {
            !matches!(blog.domain, PhpValue::Null)
                && is_empty(&blog.archived)
                && is_empty(&blog.spam)
                && is_empty(&blog.deleted)
        });
    if live.is_none() {
        return Ok(Value::Bool(false));
    }
    let base = shared.sites.base_prefix().map_err(port_error)?;
    let key = member_key(&base, &PhpValue::Int(blog_id));
    let caps = meta_get(&Value::Int(user_id), &bytes_value(key), true)?;
    let is_member = matches!(caps, Value::Array(_));
    let filtered = apply_filters(
        b"is_user_member_of_blog",
        Value::Bool(is_member),
        vec![Value::Int(user_id), Value::Int(blog_id)],
    )?;
    Ok(Value::Bool(truthy(&filtered)))
}

/// `add_user_meta( $user_id, $meta_key, $meta_value, $unique )`.
fn add_user_meta(args: &[Value]) -> R {
    meta_add(&a(args, 0), &a(args, 1), &a(args, 2), truthy(&a(args, 3)))
}

/// `delete_user_meta( $user_id, $meta_key, $meta_value )`.
fn delete_user_meta(args: &[Value]) -> R {
    meta_delete(&a(args, 0), &a(args, 1), &a(args, 2))
}

/// `get_user_meta( $user_id, $key, $single )`.
fn get_user_meta(args: &[Value]) -> R {
    meta_get(&a(args, 0), &a(args, 1), truthy(&a(args, 2)))
}

/// `update_user_meta( $user_id, $meta_key, $meta_value, $prev_value )`.
fn update_user_meta(args: &[Value]) -> R {
    meta_update(&a(args, 0), &a(args, 1), &a(args, 2), &a(args, 3))
}

/// `sanitize_user_field( $field, $value, $user_id, $context )`.
fn sanitize_user_field(args: &[Value]) -> R {
    let shared = shared()?;
    let value = sanitize_rule(
        &rust(&a(args, 0))?,
        a(args, 1),
        &rust(&a(args, 2))?,
        &rust(&a(args, 3))?,
        &shared.read_ports(),
    )
    .map_err(port_error)?;
    out(&value)
}

/// `update_user_caches( $user )` (user.php L2039-L2055): a `WP_User`'s `data`, unless it doesn't exist.
fn update_user_caches(args: &[Value]) -> R {
    let mut data = a(args, 0);
    if instance_of(&data, "WP_User")? {
        if !truthy(&call_method(&data, "exists", &[])?) {
            return Ok(Value::Bool(false));
        }
        data = prop(&data, "data")?;
    }
    let copy = crate::codec::copied(&data).map_err(thrown)?;
    let shared = shared()?;
    update_caches_rule(&copy, &shared.read_ports()).map_err(port_error)?;
    Ok(Value::Null)
}

/// `clean_user_cache( $user )` (user.php L2066-L2095): an id builds `new WP_User( $id )`.
pub(crate) fn clean_user_cache_of(user: &Value) -> R {
    let mut user = user.clone();
    if is_numeric(&rust(&user)?) {
        user = call_helper("make_user", &[user])?;
    }
    if !truthy(&call_method(&user, "exists", &[])?) {
        return Ok(Value::Null);
    }
    let keys = UserCacheKeys {
        id: rust(&prop(&user, "ID")?)?,
        login: rust(&prop(&user, "user_login")?)?,
        nicename: rust(&prop(&user, "user_nicename")?)?,
        email: rust(&prop(&user, "user_email")?)?,
    };
    let shared = shared()?;
    clean_rule(&keys, &user, &shared.read_ports()).map_err(port_error)?;
    Ok(Value::Null)
}

fn clean_user_cache(args: &[Value]) -> R {
    clean_user_cache_of(&a(args, 0))
}

/// `wp_cache_set_users_last_changed()`.
fn wp_cache_set_users_last_changed(_: &[Value]) -> R {
    let shared = shared()?;
    set_users_last_changed(&shared.read_ports()).map_err(port_error)?;
    Ok(Value::Null)
}

/// `wp_get_user_contact_methods( $user )`: `user_contactmethods` over `array()`.
fn wp_get_user_contact_methods(args: &[Value]) -> R {
    apply_filters(
        b"user_contactmethods",
        Value::Array(Vec::new()),
        vec![a(args, 0)],
    )
}

/// `_wp_get_user_contactmethods( $user )`.
fn wp_get_user_contactmethods_private(args: &[Value]) -> R {
    wp_get_user_contact_methods(args)
}

/// The password hint `wp_get_password_hint()` translates (user.php L3111).
const PASSWORD_HINT: &str = "Hint: The password should be at least twelve characters long. To make it stronger, use upper and lower case letters, numbers, and symbols like ! \" ? $ % ^ &amp; ).";

/// `wp_get_password_hint()`.
fn wp_get_password_hint(_: &[Value]) -> R {
    let hint = shared()?
        .translator
        .translate(PASSWORD_HINT, None)
        .map_err(port_error)?;
    apply_filters(b"password_hint", Value::Str(hint), Vec::new())
}

// ----- pluggable.php: the ports bound at their keys.

/// `get_userdata( $user_id )`.
fn get_userdata(args: &[Value]) -> R {
    let shared = shared()?;
    out(&shared.by_id.get_userdata(&a(args, 0)).map_err(port_error)?)
}

/// `get_user_by( $field, $value )`.
fn get_user_by(args: &[Value]) -> R {
    let shared = shared()?;
    out(&shared
        .by_field
        .get_user_by(&a(args, 0), &a(args, 1))
        .map_err(port_error)?)
}

/// `cache_users( $user_ids )`.
fn cache_users(args: &[Value]) -> R {
    let shared = shared()?;
    shared.warmer.cache_users(&a(args, 0)).map_err(port_error)?;
    Ok(Value::Null)
}

/// `cache_users()`'s default: the rule over the area's ports.
pub(crate) fn cache_users_default(ids: &HookValue) -> Result<(), UserError> {
    let shared = crate::shared().map_err(|_| unavailable())?;
    cache_users_rule(&rust_value(ids)?, &shared.read_ports())
}

/// `get_user_by()`'s default: `get_data_by()`, then PHP's `new WP_User()` and `->init( $data )`.
pub(crate) fn user_by_default(
    field: &HookValue,
    value: &HookValue,
) -> Result<HookValue, UserError> {
    let shared = crate::shared().map_err(|_| unavailable())?;
    let found = get_data_by(
        &rust_value(field)?,
        &rust_value(value)?,
        &shared.read_ports(),
    )?;
    let Some(data) = found else {
        return Ok(Value::Bool(false));
    };
    let data = crate::adapters::php_value(&rust_value(&data)?)?;
    let user = parked_helper("make_user", &[])?;
    crate::adapters::call_method(&user, "init", &[data])?;
    Ok(user)
}

pub(crate) fn unavailable() -> UserError {
    UserError::Thrown {
        class: "Error".into(),
        message: "the users area is not available".into(),
    }
}

// ----- capabilities.php.

/// The user `user_can()` and `user_can_for_site()` check: `get_userdata()` for a value that isn't an object, and an
/// anonymous user (`new WP_User( 0 )`, `init( new stdClass() )`) for none.
fn checked_user(user: &Value) -> R {
    let mut user = user.clone();
    if !is_object(&user) {
        let shared = shared()?;
        user = out(&shared.by_id.get_userdata(&user).map_err(port_error)?)?;
    }
    if !truthy(&user) {
        user = call_helper("make_user", &[Value::Int(0)])?;
        call_method(&user, "init", &[call_helper("std_object", &[])?])?;
    }
    Ok(user)
}

/// `user_can( $user, $capability, ...$args )` (capabilities.php L1010-L1022).
pub(crate) fn user_can(args: &[Value]) -> R {
    let user = checked_user(&a(args, 0))?;
    let rest: Vec<Value> = args.iter().skip(1).map(|v| v.read().into_owned()).collect();
    call_method(&user, "has_cap", &rest)
}

/// `author_can( $post, $capability, ...$args )` (L973-L986).
pub(crate) fn author_can(args: &[Value]) -> R {
    let post = call_php("get_post", &[a(args, 0)])?;
    if !truthy(&post) {
        return Ok(Value::Bool(false));
    }
    let shared = shared()?;
    let author = out(&shared
        .by_id
        .get_userdata(&prop(&post, "post_author")?)
        .map_err(port_error)?)?;
    if !truthy(&author) {
        return Ok(Value::Bool(false));
    }
    let rest: Vec<Value> = args.iter().skip(1).map(|v| v.read().into_owned()).collect();
    call_method(&author, "has_cap", &rest)
}

/// `user_can_for_site( $user, $site_id, $capability, ...$args )` (L1045-L1070).
pub(crate) fn user_can_for_site(args: &[Value]) -> R {
    let user = checked_user(&a(args, 0))?;
    let site = rust(&a(args, 1))?;
    if !valid_site_id(&site) {
        return Ok(Value::Bool(false));
    }
    let shared = shared()?;
    let switched = shared.sites.is_multisite().map_err(port_error)?
        && shared
            .sites
            .switch_to_blog(int_of(&site))
            .map_err(port_error)?;
    let mut check = vec![prop(&user, "ID")?];
    check.extend(args.iter().skip(2).map(|v| v.read().into_owned()));
    let can = user_can(&check)?;
    if switched {
        shared.sites.restore_current_blog().map_err(port_error)?;
    }
    Ok(can)
}

// ----- ms-functions.php.

/// A `WP_Error` from the users API's error value, its message already translated.
fn wp_error(error: &UserWriteError) -> R {
    let mut args = vec![word(&error.code), Value::Str(error.message.clone())];
    if !matches!(error.data, PhpValue::Null) {
        args.push(back(&error.data)?);
    }
    call_helper("make_error", &args)
}

fn write_error(code: &str, message: &str) -> R {
    let message = shared()?
        .translator
        .translate(message, None)
        .map_err(port_error)?;
    wp_error(&UserWriteError {
        code: code.into(),
        message,
        data: PhpValue::Null,
    })
}

fn restore() -> Result<(), NativeError> {
    shared()?
        .sites
        .restore_current_blog()
        .map_err(port_error)
        .map(|_| ())
}

/// `add_user_to_blog( $blog_id, $user_id, $role )` (ms-functions.php L162-L220).
fn add_user_to_blog(args: &[Value]) -> R {
    let (blog_id, user_id, role) = (a(args, 0), a(args, 1), a(args, 2));
    let shared = shared()?;
    shared
        .sites
        .switch_to_blog(int_of(&rust(&blog_id)?))
        .map_err(port_error)?;
    let user = out(&shared.by_id.get_userdata(&user_id).map_err(port_error)?)?;
    if !truthy(&user) {
        restore()?;
        return write_error("user_does_not_exist", "The requested user does not exist.");
    }
    let can = apply_filters(
        b"can_add_user_to_blog",
        Value::Bool(true),
        vec![user_id.clone(), role.clone(), blog_id.clone()],
    )?;
    if !matches!(can, Value::Bool(true)) {
        restore()?;
        if instance_of(&can, "WP_Error")? {
            return Ok(can);
        }
        return write_error("user_cannot_be_added", "User cannot be added to this site.");
    }
    if !truthy(&meta_get(&user_id, &word("primary_blog"), true)?) {
        let empty = Value::Str(String::new());
        meta_update(&user_id, &word("primary_blog"), &blog_id, &empty)?;
        let domain = shared
            .sites
            .site(int_of(&rust(&blog_id)?))
            .map_err(port_error)?
            .map_or(PhpValue::Null, |site| site.domain);
        meta_update(&user_id, &word("source_domain"), &back(&domain)?, &empty)?;
    }
    call_method(&user, "set_role", std::slice::from_ref(&role))?;
    do_action(
        "add_user_to_blog",
        vec![user_id.clone(), role, blog_id.clone()],
    )?;
    clean_user_cache_of(&user_id)?;
    let mut key = to_php_string(&rust(&blog_id)?);
    key.extend_from_slice(b"_user_count");
    let cache: &dyn ObjectCache = shared.cache.as_ref();
    cache
        .delete(&bytes_value(key), &word("blog-details"))
        .map_err(|e| port_error(UserError::Cache(e.to_string())))?;
    restore()?;
    Ok(Value::Bool(true))
}

/// `remove_user_from_blog( $user_id, $blog_id, $reassign )` (ms-functions.php L240-L316).
fn remove_user_from_blog(args: &[Value]) -> R {
    let reassign = a(args, 2);
    let user_id = int_of(&rust(&a(args, 0))?);
    let blog_id = int_of(&rust(&a(args, 1))?);
    let shared = shared()?;
    shared.sites.switch_to_blog(blog_id).map_err(port_error)?;
    do_action(
        "remove_user_from_blog",
        vec![Value::Int(user_id), Value::Int(blog_id), reassign.clone()],
    )?;
    let id = Value::Int(user_id);
    let empty = Value::Str(String::new());
    let primary = int_of(&rust(&meta_get(&id, &word("primary_blog"), true)?)?);
    if primary == blog_id {
        // Each site's fields as the objects hold them (copied, so `userblog_id` and `domain` read as values).
        let blogs =
            crate::codec::copied(&blogs_of_user(&id, &Value::Bool(false))?).map_err(thrown)?;
        let (new_id, new_domain) = new_primary(&blogs, blog_id);
        meta_update(&id, &word("primary_blog"), &back(&new_id)?, &empty)?;
        meta_update(&id, &word("source_domain"), &back(&new_domain)?, &empty)?;
    }
    let user = out(&shared.by_id.get_userdata(&id).map_err(port_error)?)?;
    if !truthy(&user) {
        restore()?;
        return write_error("user_does_not_exist", "That user does not exist.");
    }
    call_method(&user, "remove_all_caps", &[])?;
    let blogs = blogs_of_user(&id, &Value::Bool(false))?;
    if matches!(call_php("count", &[blogs])?, Value::Int(0)) {
        meta_update(&id, &word("primary_blog"), &empty, &empty)?;
        meta_update(&id, &word("source_domain"), &empty, &empty)?;
    }
    if truthy(&reassign) {
        let to = int_of(&rust(&reassign)?);
        reassign_author(user_id, to, shared.wpdb.as_ref(), shared.cleaners.as_ref())
            .map_err(port_error)?;
    }
    clean_user_cache_of(&id)?;
    restore()?;
    Ok(Value::Bool(true))
}

/// `is_user_spammy( $user )` (ms-functions.php L2371-L2381): `'1' === $user->spam`, a string.
fn is_user_spammy(args: &[Value]) -> R {
    let mut user = a(args, 0);
    if !instance_of(&user, "WP_User")? {
        let shared = shared()?;
        user = if truthy(&user) {
            out(&shared
                .by_field
                .get_user_by(&word("login"), &user)
                .map_err(port_error)?)?
        } else {
            out(&shared.users.current_user().map_err(port_error)?)?
        };
    }
    if !truthy(&user) || !truthy(&call_helper("isset_prop", &[user.clone(), word("spam")])?) {
        return Ok(Value::Bool(false));
    }
    let spam = rust(&prop(&user, "spam")?)?;
    Ok(Value::Bool(is_spammy(Some(&spam))))
}

/// The native functions, by their names under [`crate::NATIVE`].
pub(crate) const ENTRIES: &[(&str, Native)] = &[
    ("user___construct", user_construct),
    ("user_init", user_init),
    ("user_get_data_by", user_get_data_by),
    ("user___isset", user_isset),
    ("user___get", user_get_magic),
    ("user___set", user_set_magic),
    ("user___unset", user_unset_magic),
    ("user_exists", user_exists),
    ("user_get", user_get),
    ("user_has_prop", user_has_prop),
    ("user_to_array", user_to_array),
    ("user___call", user_call_magic),
    ("user__init_caps", user_init_caps),
    ("user_get_role_caps", user_get_role_caps),
    ("user_add_role", user_add_role),
    ("user_remove_role", user_remove_role),
    ("user_set_role", user_set_role),
    ("user_level_reduction", user_level_reduction),
    ("user_update_user_level_from_caps", user_update_level),
    ("user_add_cap", user_add_cap),
    ("user_remove_cap", user_remove_cap),
    ("user_remove_all_caps", user_remove_all_caps),
    ("user_has_cap", user_has_cap),
    ("user_translate_level_to_cap", user_translate_level),
    ("user_for_blog", user_for_blog),
    ("user_for_site", user_for_site),
    ("user_get_site_id", user_get_site_id),
    ("user_get_caps_data", user_get_caps_data),
    ("get_user_option", get_user_option),
    ("update_user_option", update_user_option),
    ("delete_user_option", delete_user_option),
    ("get_user", get_user),
    ("get_blogs_of_user", get_blogs_of_user),
    ("is_user_member_of_blog", is_user_member_of_blog),
    ("add_user_meta", add_user_meta),
    ("delete_user_meta", delete_user_meta),
    ("get_user_meta", get_user_meta),
    ("update_user_meta", update_user_meta),
    ("sanitize_user_field", sanitize_user_field),
    ("update_user_caches", update_user_caches),
    ("clean_user_cache", clean_user_cache),
    (
        "wp_cache_set_users_last_changed",
        wp_cache_set_users_last_changed,
    ),
    ("wp_get_user_contact_methods", wp_get_user_contact_methods),
    (
        "_wp_get_user_contactmethods",
        wp_get_user_contactmethods_private,
    ),
    ("wp_get_password_hint", wp_get_password_hint),
    ("get_userdata", get_userdata),
    ("get_user_by", get_user_by),
    ("cache_users", cache_users),
    ("user_can", user_can),
    ("author_can", author_can),
    ("user_can_for_site", user_can_for_site),
    ("add_user_to_blog", add_user_to_blog),
    ("remove_user_from_blog", remove_user_from_blog),
    ("is_user_spammy", is_user_spammy),
];
