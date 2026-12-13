//! The native functions `roles.php` calls (`SpeedySpec\WpUsers\Native\…`): `WP_Roles`' and `WP_Role`'s methods and
//! capabilities.php's roles, capability mapping and super-admin functions (WordPress 7.2-RC2), in WordPress's step
//! order.
//!
//! The rules are the Rust ones (`speedyspec-wp-users`). These functions do what the rules leave to them: read and
//! write the role objects (PHP's `$wp_roles` is authoritative during a request, so a plugin's change is seen), call
//! the objects' methods through PHP dispatch where WordPress calls `$this->…` (so a subclass's override runs), make
//! each `WP_Role` with PHP's `new`, and run every filter and action through the Hook API with PHP's own values.

use std::cell::Cell;

use speedyspec_php::ext_php_rs::builders::FunctionBuilder;
use speedyspec_php::native::{self, NativeError};
use speedyspec_php_ext::{Key, Value};
use speedyspec_php_serialize::semantics::{is_empty, to_php_int, to_php_string};
use speedyspec_php_serialize::{PhpKey, PhpValue};
use speedyspec_wp_hooks_contracts::{HookApi, HookName, HookValue};
use speedyspec_wp_options_contracts::Options;
use speedyspec_wp_users::{
    MapMetaCap, RoleWrite, add_cap, add_role, finish_add_role, grant_install_languages,
    grant_resume_extensions, grant_site_health, grant_super_admin, is_super_admin, remove_cap,
    remove_role, revoke_super_admin, role_entries, role_key, role_names, site_health_needs_check,
    super_admins,
};
use speedyspec_wp_users_contracts::{RolesState, SiteId, UserError};

use crate::adapters::{failed, is_parked, key_value, restore_parked, take_parked};
use crate::codec::{Thrown, from_php, helper, method, php, to_php};
use crate::shared;

/// The namespace of the native functions.
pub const NATIVE: &str = "SpeedySpec\\WpUsers\\Native\\";

thread_local! {
    /// How many native users functions are running, one inside another.
    static DEPTH: Cell<usize> = const { Cell::new(0) };
}

pub(crate) type R = Result<Value, NativeError>;
pub(crate) type Native = fn(&[Value]) -> R;

pub(crate) fn a(args: &[Value], i: usize) -> Value {
    args.get(i)
        .map(|v| v.read().into_owned())
        .unwrap_or(Value::Null)
}

pub(crate) fn thrown(t: Thrown) -> NativeError {
    match t.0 {
        Some(exception) => NativeError::Rethrow(exception),
        None => NativeError::Silent,
    }
}

/// A port's or rule's failure as PHP sees it: the parked exception (rethrown by [`guarded`]), or the error WordPress's
/// own code would raise.
pub(crate) fn port_error(error: UserError) -> NativeError {
    if is_parked() {
        return NativeError::Silent;
    }
    match error {
        UserError::Type(message) => NativeError::throw("TypeError", message),
        UserError::Thrown { class, message } => NativeError::throw(&class, message),
        other => NativeError::throw("Error", other.to_string()),
    }
}

pub(crate) fn call_helper(name: &str, args: &[Value]) -> R {
    helper(name, args)
        .map(|v| v.read().into_owned())
        .map_err(thrown)
}

pub(crate) fn call_php(name: &str, args: &[Value]) -> R {
    php(name, args)
        .map(|v| v.read().into_owned())
        .map_err(thrown)
}

pub(crate) fn call_method(object: &Value, name: &str, args: &[Value]) -> R {
    method(object, name, args)
        .map(|v| v.read().into_owned())
        .map_err(thrown)
}

/// `$object->$name( ...$args )` from inside its class: a protected method runs, and an override wins.
pub(crate) fn call_in(object: &Value, name: &str, args: Vec<Value>) -> R {
    let list = Value::Array(
        args.into_iter()
            .enumerate()
            .map(|(i, v)| (Key::Int(i as i64), v))
            .collect(),
    );
    call_helper("call_in", &[object.clone(), word(name), list])
}

pub(crate) fn word(text: &str) -> Value {
    Value::Str(text.into())
}

pub(crate) fn rust(value: &Value) -> Result<PhpValue, NativeError> {
    from_php(value).map_err(thrown)
}

pub(crate) fn back(value: &PhpValue) -> R {
    to_php(value).map_err(thrown)
}

pub(crate) fn hook_name(name: &str) -> HookName {
    HookName::from(HookValue::Str(name.into()))
}

/// A `WP_Roles` object's properties as the rules' state.
fn state_of(object: &Value) -> Result<RolesState, NativeError> {
    match rust(&call_helper("vars", std::slice::from_ref(object))?)? {
        PhpValue::Array(props) => Ok(RolesState::from_properties(props)),
        _ => Ok(RolesState::default()),
    }
}

/// `$object->$property = $value` for each pair, in order, from inside the class.
fn assign(object: &Value, props: Vec<(&str, PhpValue)>) -> Result<(), NativeError> {
    let props = PhpValue::Array(
        props
            .into_iter()
            .map(|(k, v)| (PhpKey::Str(k.as_bytes().to_vec()), v))
            .collect(),
    );
    call_helper("assign", &[object.clone(), back(&props)?]).map(|_| ())
}

/// A global's value, or `None` when it is unset.
pub(crate) fn global(name: &str) -> Result<Option<Value>, NativeError> {
    match call_helper("global_value", &[word(name)])? {
        Value::Array(mut items) if items.len() == 1 => Ok(Some(items.remove(0).1)),
        _ => Ok(None),
    }
}

/// `empty( $GLOBALS[ $name ] )`.
fn global_empty(name: &str) -> Result<bool, NativeError> {
    Ok(match global(name)? {
        Some(value) => is_empty(&rust(&value)?),
        None => true,
    })
}

/// Saves `roles` to the role option where WordPress writes it: the current site's options.
fn save(state: &RolesState, write: RoleWrite) -> Result<(), NativeError> {
    let RoleWrite::Save { autoload } = write else {
        return Ok(());
    };
    let shared = shared()?;
    let site = shared.sites.current_blog_id().map_err(port_error)?;
    shared
        .store
        .save(
            SiteId(site),
            &to_php_string(&state.role_key),
            &state.roles,
            autoload,
        )
        .map_err(port_error)
}

/// `WP_Roles::__construct( $site_id )` (class-wp-roles.php L80-L86).
fn roles_construct(args: &[Value]) -> R {
    let this = a(args, 0);
    assign(
        &this,
        vec![("use_db", PhpValue::Bool(global_empty("wp_user_roles")?))],
    )?;
    call_in(&this, "for_site", vec![a(args, 1)])?;
    Ok(Value::Null)
}

/// `WP_Roles::__call( $name, $arguments )` (L101-L107): only `_init`, which is protected.
fn roles_call(args: &[Value]) -> R {
    let this = a(args, 0);
    if !matches!(a(args, 1), Value::Str(ref name) if name == "_init") {
        return Ok(Value::Bool(false));
    }
    let arguments = match a(args, 2) {
        Value::Array(items) => items.into_iter().map(|(_, v)| v).collect(),
        _ => Vec::new(),
    };
    call_in(&this, "_init", arguments)
}

fn deprecated_then_for_site(this: &Value, method: &str, version: &str) -> R {
    shared()?
        .notices
        .deprecated_function(method, version, "WP_Roles::for_site()")
        .map_err(port_error)?;
    call_in(this, "for_site", Vec::new())?;
    Ok(Value::Null)
}

/// `WP_Roles::_init()` (L118-L122).
fn roles_init_deprecated(args: &[Value]) -> R {
    deprecated_then_for_site(&a(args, 0), "WP_Roles::_init", "4.9.0")
}

/// `WP_Roles::reinit()` (L131-L135).
fn roles_reinit(args: &[Value]) -> R {
    deprecated_then_for_site(&a(args, 0), "WP_Roles::reinit", "4.7.0")
}

/// `WP_Roles::add_role()` (L148-L168).
fn roles_add_role(args: &[Value]) -> R {
    let (this, role, display_name) = (a(args, 0), a(args, 1), a(args, 2));
    let capabilities = if args.len() > 3 {
        a(args, 3)
    } else {
        Value::Array(Vec::new())
    };
    let mut state = state_of(&this)?;
    let (made, write) = add_role(
        &mut state,
        &rust(&role)?,
        &rust(&display_name)?,
        &rust(&capabilities)?,
    );
    let Some(capabilities) = made else {
        return Ok(Value::Null);
    };
    assign(&this, vec![("roles", state.roles.clone())])?;
    save(&state, write)?;
    let object = call_helper("make_role", &[role.clone(), back(&capabilities)?])?;
    call_helper(
        "set_entry",
        &[
            this.clone(),
            word("role_objects"),
            role.clone(),
            object.clone(),
        ],
    )?;
    finish_add_role(&mut state, &rust(&role)?, &rust(&display_name)?);
    call_helper("set_entry", &[this, word("role_names"), role, display_name])?;
    Ok(object)
}

/// `WP_Roles::remove_role()` (L177-L198).
fn roles_remove_role(args: &[Value]) -> R {
    let (this, role) = (a(args, 0), a(args, 1));
    let mut state = state_of(&this)?;
    let (removed, write) = remove_role(&mut state, &rust(&role)?);
    if !removed {
        return Ok(Value::Null);
    }
    assign(
        &this,
        vec![
            ("role_objects", state.role_objects.clone()),
            ("role_names", state.role_names.clone()),
            ("roles", state.roles.clone()),
        ],
    )?;
    save(&state, write)?;
    let shared = shared()?;
    let options: &dyn Options = &shared.options;
    let default_role = options
        .get_option("default_role", None)
        .map_err(|e| port_error(UserError::Options(e.to_string())))?;
    let default_role = from_php(&default_role).map_err(thrown)?;
    if default_role == rust(&role)? && matches!(default_role, PhpValue::Str(_)) {
        options
            .update_option(
                "default_role",
                HookValue::Str("subscriber".into()),
                HookValue::Null,
            )
            .map_err(|e| port_error(UserError::Options(e.to_string())))?;
    }
    Ok(Value::Null)
}

fn cap_change(args: &[Value], add: bool) -> R {
    let (this, role, cap) = (a(args, 0), a(args, 1), a(args, 2));
    let mut state = state_of(&this)?;
    let write = if add {
        let grant = if args.len() > 3 {
            a(args, 3)
        } else {
            Value::Bool(true)
        };
        add_cap(&mut state, &rust(&role)?, &rust(&cap)?, &rust(&grant)?)
    } else {
        remove_cap(&mut state, &rust(&role)?, &rust(&cap)?)
    };
    if !matches!(write, RoleWrite::None) || is_empty(&state.use_db) {
        assign(&this, vec![("roles", state.roles.clone())])?;
    }
    save(&state, write)?;
    Ok(Value::Null)
}

/// `WP_Roles::add_cap()` (L210-L217).
fn roles_add_cap(args: &[Value]) -> R {
    cap_change(args, true)
}

/// `WP_Roles::remove_cap()` (L230-L238).
fn roles_remove_cap(args: &[Value]) -> R {
    cap_change(args, false)
}

/// `WP_Roles::get_role()` (L249-L251).
fn roles_get_role(args: &[Value]) -> R {
    call_helper(
        "entry_or_null",
        &[a(args, 0), word("role_objects"), a(args, 1)],
    )
}

/// `WP_Roles::get_names()` (L260-L262).
fn roles_get_names(args: &[Value]) -> R {
    call_helper("prop", &[a(args, 0), word("role_names")])
}

/// `WP_Roles::is_role()` (L273-L275).
fn roles_is_role(args: &[Value]) -> R {
    call_helper("has_entry", &[a(args, 0), word("role_names"), a(args, 1)])
}

/// `WP_Roles::init_roles()` (L282-L303): a `WP_Role` per role, made by PHP's `new`, the names, then `wp_roles_init`.
fn roles_init_roles(args: &[Value]) -> R {
    let this = a(args, 0);
    let roles = rust(&call_helper("prop", &[this.clone(), word("roles")])?)?;
    if is_empty(&roles) {
        return Ok(Value::Null);
    }
    let mut objects = Vec::new();
    for (key, capabilities) in role_entries(&roles) {
        let object = call_helper("make_role", &[key_value(&key), back(&capabilities)?])?;
        objects.push((key_of(&key), object));
    }
    let names = role_names(&roles);
    call_helper(
        "assign",
        &[
            this.clone(),
            Value::Array(vec![
                (Key::Str("role_objects".into()), Value::Array(objects)),
                (
                    Key::Str("role_names".into()),
                    back(&PhpValue::Array(names))?,
                ),
            ]),
        ],
    )?;
    let shared = shared()?;
    let hooks: &dyn HookApi = &shared.hooks;
    hooks
        .do_action(&hook_name("wp_roles_init"), vec![this])
        .map_err(|e| port_error(UserError::Hook(e.to_string())))?;
    Ok(Value::Null)
}

fn key_of(key: &PhpKey) -> Key {
    match key {
        PhpKey::Int(i) => Key::Int(*i),
        PhpKey::Str(s) => Key::Str(String::from_utf8_lossy(s).into_owned()),
    }
}

/// `WP_Roles::for_site()` (L314-L336).
fn roles_for_site(args: &[Value]) -> R {
    let this = a(args, 0);
    let site_id = rust(&a(args, 1))?;
    let shared = shared()?;
    let site = if is_empty(&site_id) {
        shared.sites.current_blog_id().map_err(port_error)? as i64
    } else {
        to_php_int(&site_id).abs()
    };
    let prefix = shared
        .sites
        .blog_prefix(site.max(0) as u64)
        .map_err(port_error)?;
    assign(
        &this,
        vec![
            ("site_id", PhpValue::Int(site)),
            ("role_key", PhpValue::Str(role_key(&prefix))),
        ],
    )?;
    let state = state_of(&this)?;
    if !is_empty(&state.roles) && is_empty(&state.use_db) {
        return Ok(Value::Null);
    }
    let data = call_in(&this, "get_roles_data", Vec::new())?;
    call_helper(
        "assign",
        &[
            this.clone(),
            Value::Array(vec![(Key::Str("roles".into()), data)]),
        ],
    )?;
    call_in(&this, "init_roles", Vec::new())?;
    Ok(Value::Null)
}

/// `WP_Roles::get_site_id()` (L345-L347).
fn roles_get_site_id(args: &[Value]) -> R {
    back(&state_of(&a(args, 0))?.site_id)
}

/// `WP_Roles::get_roles_data()` (L358-L376): the `$wp_user_roles` global, another site's option (with
/// `wp_switch_roles_and_user` off `switch_blog` meanwhile), or the current site's.
fn roles_get_roles_data(args: &[Value]) -> R {
    if let Some(roles) = global("wp_user_roles")?
        && !is_empty(&rust(&roles)?)
    {
        return Ok(roles);
    }
    let state = state_of(&a(args, 0))?;
    let shared = shared()?;
    let key = to_php_string(&state.role_key);
    let current = shared.sites.current_blog_id().map_err(port_error)?;
    if shared.sites.is_multisite().map_err(port_error)?
        && state.site_id != PhpValue::Int(current as i64)
    {
        call_helper("unhook_switch", &[])?;
        let site = to_php_int(&state.site_id).max(0) as u64;
        let roles = shared.store.load(SiteId(site), &key).map_err(port_error)?;
        call_helper("rehook_switch", &[])?;
        return back(&roles);
    }
    back(
        &shared
            .store
            .load(SiteId(current), &key)
            .map_err(port_error)?,
    )
}

/// `WP_Role::add_cap()` (class-wp-role.php L58-L61).
fn role_add_cap(args: &[Value]) -> R {
    let (this, cap) = (a(args, 0), a(args, 1));
    let grant = if args.len() > 2 {
        a(args, 2)
    } else {
        Value::Bool(true)
    };
    call_helper(
        "set_entry",
        &[
            this.clone(),
            word("capabilities"),
            cap.clone(),
            grant.clone(),
        ],
    )?;
    let name = call_helper("prop", &[this, word("name")])?;
    let roles = call_php("wp_roles", &[])?;
    call_method(&roles, "add_cap", &[name, cap, grant])?;
    Ok(Value::Null)
}

/// `WP_Role::remove_cap()` (L73-L76).
fn role_remove_cap(args: &[Value]) -> R {
    let (this, cap) = (a(args, 0), a(args, 1));
    call_helper(
        "unset_entry",
        &[this.clone(), word("capabilities"), cap.clone()],
    )?;
    let name = call_helper("prop", &[this, word("name")])?;
    let roles = call_php("wp_roles", &[])?;
    call_method(&roles, "remove_cap", &[name, cap])?;
    Ok(Value::Null)
}

/// `WP_Role::has_cap()` (L90-L111): the `role_has_cap` filter, then the capability's grant when it isn't `empty()`.
fn role_has_cap(args: &[Value]) -> R {
    let (this, cap) = (a(args, 0), a(args, 1));
    let capabilities = call_helper("prop", &[this.clone(), word("capabilities")])?;
    let name = call_helper("prop", &[this, word("name")])?;
    let shared = shared()?;
    let hooks: &dyn HookApi = &shared.hooks;
    let filtered = hooks
        .apply_filters(
            &hook_name("role_has_cap"),
            capabilities,
            vec![cap.clone(), name],
        )
        .map_err(|e| port_error(UserError::Hook(e.to_string())))?;
    let key = speedyspec_php_serialize::semantics::to_array_key(&rust(&cap)?);
    if let (Value::Array(items), Some(key)) = (filtered.read().into_owned(), key) {
        let key = key_of(&key);
        if let Some((_, grant)) = items.into_iter().find(|(k, _)| *k == key)
            && !is_empty(&rust(&grant)?)
        {
            return Ok(grant);
        }
    }
    Ok(Value::Bool(false))
}

/// `map_meta_cap( $cap, $user_id, ...$args )`: recursive calls go back through PHP's `map_meta_cap()`.
fn map_meta_cap(args: &[Value]) -> R {
    let shared = shared()?;
    let cap = rust(&a(args, 0))?;
    let user_id = rust(&a(args, 1))?;
    let rest: Vec<HookValue> = args.iter().skip(2).map(|v| v.read().into_owned()).collect();
    let reenter =
        |cap: &PhpValue, user_id: &PhpValue, args: &[HookValue]| -> Result<HookValue, UserError> {
            let mut all = vec![
                to_php(cap).map_err(failed)?,
                to_php(user_id).map_err(failed)?,
            ];
            all.extend(args.iter().cloned());
            php("map_meta_cap", &all)
                .map(|v| v.read().into_owned())
                .map_err(failed)
        };
    let ports = shared.ports(None).map_err(port_error)?;
    MapMetaCap::reentering(ports, &reenter)
        .map(&cap, &user_id, &rest)
        .map_err(port_error)
}

fn wp_roles_call(method_name: &str, args: Vec<Value>) -> R {
    let roles = call_php("wp_roles", &[])?;
    call_method(&roles, method_name, &args)
}

/// `get_role( $role )`.
fn get_role(args: &[Value]) -> R {
    wp_roles_call("get_role", vec![a(args, 0)])
}

/// `add_role( $role, $display_name, $capabilities )`: `null` for an `empty()` role.
fn add_role_function(args: &[Value]) -> R {
    if is_empty(&rust(&a(args, 0))?) {
        return Ok(Value::Null);
    }
    let capabilities = if args.len() > 2 {
        a(args, 2)
    } else {
        Value::Array(Vec::new())
    };
    wp_roles_call("add_role", vec![a(args, 0), a(args, 1), capabilities])
}

/// `remove_role( $role )`.
fn remove_role_function(args: &[Value]) -> R {
    wp_roles_call("remove_role", vec![a(args, 0)])?;
    Ok(Value::Null)
}

/// `get_super_admins()`.
fn get_super_admins(_: &[Value]) -> R {
    let shared = shared()?;
    let ports = shared.ports(None).map_err(port_error)?;
    back(&super_admins(&ports).map_err(port_error)?)
}

/// `is_super_admin( $user_id )`.
fn is_super_admin_function(args: &[Value]) -> R {
    let user = if args.is_empty() {
        PhpValue::Bool(false)
    } else {
        rust(&a(args, 0))?
    };
    let shared = shared()?;
    let ports = shared.ports(None).map_err(port_error)?;
    Ok(Value::Bool(
        is_super_admin(&user, &ports).map_err(port_error)?,
    ))
}

/// `grant_super_admin( $user_id )`.
fn grant_super_admin_function(args: &[Value]) -> R {
    let shared = shared()?;
    let ports = shared.ports(None).map_err(port_error)?;
    Ok(Value::Bool(
        grant_super_admin(&rust(&a(args, 0))?, &ports).map_err(port_error)?,
    ))
}

/// `revoke_super_admin( $user_id )`.
fn revoke_super_admin_function(args: &[Value]) -> R {
    let shared = shared()?;
    let ports = shared.ports(None).map_err(port_error)?;
    Ok(Value::Bool(
        revoke_super_admin(&rust(&a(args, 0))?, &ports).map_err(port_error)?,
    ))
}

/// `wp_maybe_grant_install_languages_cap( $allcaps )`.
fn grant_install_languages_function(args: &[Value]) -> R {
    back(&grant_install_languages(rust(&a(args, 0))?))
}

/// `wp_maybe_grant_resume_extensions_caps( $allcaps )`.
fn grant_resume_extensions_function(args: &[Value]) -> R {
    back(&grant_resume_extensions(rust(&a(args, 0))?))
}

/// `wp_maybe_grant_site_health_caps( $allcaps, $caps, $args, $user )`: `is_super_admin( $user->ID )` only on
/// multisite, and only when `install_plugins` is granted.
fn grant_site_health_function(args: &[Value]) -> R {
    let allcaps = rust(&a(args, 0))?;
    let mut ok = false;
    if site_health_needs_check(&allcaps) {
        let shared = shared()?;
        ok = !shared.sites.is_multisite().map_err(port_error)? || {
            let id = rust(&call_helper("prop", &[a(args, 3), word("ID")])?)?;
            let ports = shared.ports(None).map_err(port_error)?;
            is_super_admin(&id, &ports).map_err(port_error)?
        };
    }
    back(&grant_site_health(allcaps, ok))
}

/// Runs `f`, then rethrows the first exception the work met: the callback's own, a port's parked one, or one `wpdb`
/// hid behind an empty answer (`take_hook_error()`, a `query` callback's). A call nested in another (from a hook
/// callback) keeps the outer call's parked exception, and `wpdb`'s, for it.
fn guarded(f: Native, args: &[Value]) -> R {
    let depth = DEPTH.with(|d| {
        d.set(d.get() + 1);
        d.get()
    });
    let outer = take_parked().filter(|_| depth > 1);
    let outer_hidden = speedyspec_wp_db_contracts::take_hook_error().filter(|_| depth > 1);
    let result = crate::codec::entered(|| f(args));
    let parked = take_parked();
    let hidden = speedyspec_wp_db_contracts::take_hook_error();
    if let Some(outer) = outer {
        restore_parked(outer);
    }
    if let Some(outer) = outer_hidden {
        // The `From` conversion puts it back in `wpdb`'s side channel.
        let _: speedyspec_wp_db_contracts::WpDbError = outer.into();
    }
    DEPTH.with(|d| d.set(d.get() - 1));
    match (result, parked, hidden) {
        (Err(NativeError::Rethrow(exception)), _, _) => Err(NativeError::Rethrow(exception)),
        (_, Some(exception), _) => Err(NativeError::Rethrow(exception)),
        (_, None, Some(hook)) => Err(
            match hook
                .payload
                .as_ref()
                .and_then(|p| p.downcast_ref::<Value>())
            {
                Some(exception) => NativeError::Rethrow(exception.clone()),
                None => NativeError::throw("Error", hook.message),
            },
        ),
        (other, None, None) => other,
    }
}

/// How many native users functions are running now: 0 when a Rust caller (not PHP) reached a port.
pub(crate) fn depth() -> usize {
    DEPTH.with(Cell::get)
}

/// Runs `body` as a native function's body (its live values scoped, the depth counted), for a Rust caller that rethrows
/// or reports the parked exception itself: the consumers' adapters.
pub(crate) fn as_native<T>(body: impl FnOnce() -> T) -> T {
    DEPTH.with(|d| d.set(d.get() + 1));
    let result = crate::codec::entered(body);
    DEPTH.with(|d| d.set(d.get() - 1));
    result
}

/// Forgets how deeply native functions were nested, at the end of a request.
pub(crate) fn reset_depth() {
    DEPTH.with(|d| d.set(0));
}

/// The native functions, by their names under [`NATIVE`].
const ENTRIES: &[(&str, Native)] = &[
    ("roles_construct", roles_construct),
    ("roles_call", roles_call),
    ("roles_init_deprecated", roles_init_deprecated),
    ("roles_reinit", roles_reinit),
    ("roles_add_role", roles_add_role),
    ("roles_remove_role", roles_remove_role),
    ("roles_add_cap", roles_add_cap),
    ("roles_remove_cap", roles_remove_cap),
    ("roles_get_role", roles_get_role),
    ("roles_get_names", roles_get_names),
    ("roles_is_role", roles_is_role),
    ("roles_init_roles", roles_init_roles),
    ("roles_for_site", roles_for_site),
    ("roles_get_site_id", roles_get_site_id),
    ("roles_get_roles_data", roles_get_roles_data),
    ("role_add_cap", role_add_cap),
    ("role_remove_cap", role_remove_cap),
    ("role_has_cap", role_has_cap),
    ("map_meta_cap", map_meta_cap),
    ("get_role", get_role),
    ("add_role", add_role_function),
    ("remove_role", remove_role_function),
    ("get_super_admins", get_super_admins),
    ("is_super_admin", is_super_admin_function),
    ("grant_super_admin", grant_super_admin_function),
    ("revoke_super_admin", revoke_super_admin_function),
    (
        "wp_maybe_grant_install_languages_cap",
        grant_install_languages_function,
    ),
    (
        "wp_maybe_grant_resume_extensions_caps",
        grant_resume_extensions_function,
    ),
    (
        "wp_maybe_grant_site_health_caps",
        grant_site_health_function,
    ),
];

pub(crate) fn functions() -> Vec<FunctionBuilder<'static>> {
    ENTRIES
        .iter()
        .chain(crate::user_native::ENTRIES)
        .chain(crate::current_native::ENTRIES)
        .chain(crate::query_native::ENTRIES)
        .chain(crate::counts_native::ENTRIES)
        .chain(crate::write_native::ENTRIES)
        .chain(crate::keys_native::ENTRIES)
        .chain(crate::sessions_native::ENTRIES)
        .chain(crate::auth_native::ENTRIES)
        .map(|&(name, f)| {
            native::function(&format!("{NATIVE}{name}"), move |args: &[Value]| {
                guarded(f, args)
            })
        })
        .collect()
}
