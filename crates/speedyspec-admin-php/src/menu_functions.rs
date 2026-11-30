//! WordPress's admin menu functions (`wp-admin/includes/plugin.php`), native: the same arguments, globals (`$menu`,
//! `$submenu`, `$admin_page_hooks`, `$_registered_pages`, `$_parent_pages`, `$_wp_real_parent_file`,
//! `$_wp_submenu_nopriv`, `$_wp_nopriv_pages`, `$parent_file`), hook names and return values.

use speedyspec_hooks::{Key, Value};
use speedyspec_php::native::NativeError;

use crate::php_array::{
    self, get, key_of, key_of_str, list, position_key, push, set, set_global_2, with_global,
};
use crate::wp::{
    call, current_user_can, doing_it_wrong, empty, numeric, text_of, translate, truthy,
};

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

/// An optional argument: `$default` when not passed.
fn arg_or(args: &[Value], i: usize, default: Value) -> Value {
    args.get(i).cloned().unwrap_or(default)
}

fn global(name: &str) -> Option<Value> {
    speedyspec_php::global(name)
}

fn global_items(name: &str) -> Vec<(Key, Value)> {
    php_array::items(global(name))
}

/// `$GLOBALS[$name][$key]`, when set.
fn global_get(name: &str, key: &Key) -> Option<Value> {
    get(&global_items(name), key)
        .cloned()
        .filter(|v| !matches!(v, Value::Null))
}

fn item_slug(item: &Value) -> Option<String> {
    match item {
        Value::Array(fields) => get(fields, &Key::Int(2)).map(text_of),
        _ => None,
    }
}

fn plugin_basename(file: &Value) -> Result<String, NativeError> {
    Ok(text_of(&call(
        "plugin_basename",
        std::slice::from_ref(file),
    )?))
}

/// `get_admin_page_parent( $parent_page = '' )`.
pub(crate) fn get_admin_page_parent(parent_page: &str) -> Result<String, NativeError> {
    let real = |page: &str| -> String {
        global_get("_wp_real_parent_file", &key_of_str(page))
            .map_or_else(|| page.to_owned(), |v| text_of(&v))
    };
    let set_parent_file = |file: &str| {
        let _ = speedyspec_php::set_global("parent_file", &Value::Str(file.to_owned()));
    };
    if !parent_page.is_empty() && parent_page != "0" && parent_page != "admin.php" {
        return Ok(real(parent_page));
    }
    let pagenow = global("pagenow").map(|v| text_of(&v)).unwrap_or_default();
    let typenow = global("typenow").filter(|v| !empty(v)).map(|v| text_of(&v));
    let plugin_page = global("plugin_page")
        .filter(|v| !matches!(v, Value::Null))
        .map(|v| text_of(&v));
    if pagenow == "admin.php"
        && let Some(plugin_page) = &plugin_page
    {
        let in_menu = global_items("menu")
            .iter()
            .any(|(_, item)| item_slug(item).as_deref() == Some(plugin_page));
        let nopriv = global_get("_wp_menu_nopriv", &key_of_str(plugin_page)).is_some();
        if in_menu || nopriv {
            set_parent_file(plugin_page);
            return Ok(real(plugin_page));
        }
    }
    if let Some(plugin_page) = &plugin_page {
        let nopriv = match global_get("_wp_submenu_nopriv", &key_of_str(&pagenow)) {
            Some(Value::Array(pages)) => {
                get(&pages, &key_of_str(plugin_page)).is_some_and(|v| !matches!(v, Value::Null))
            }
            _ => false,
        };
        if nopriv {
            set_parent_file(&pagenow);
            return Ok(real(&pagenow));
        }
    }
    let parent_file = global("parent_file")
        .map(|v| text_of(&v))
        .unwrap_or_default();
    for (parent_key, items) in global_items("submenu") {
        let Value::Array(items) = items else { continue };
        let mut parent = php_array::key_text(&parent_key);
        for (_, item) in &items {
            if global_get("_wp_real_parent_file", &key_of_str(&parent)).is_some() {
                parent = real(&parent);
            }
            let slug = item_slug(item).unwrap_or_default();
            let found = match &typenow {
                Some(typenow) => format!("{pagenow}?post_type={typenow}") == slug,
                None => pagenow == slug && (parent_file.is_empty() || !parent_file.contains('?')),
            } || plugin_page.as_deref() == Some(slug.as_str());
            if found {
                set_parent_file(&parent);
                return Ok(parent);
            }
        }
    }
    if parent_file.is_empty() {
        set_parent_file("");
    }
    Ok(String::new())
}

/// `get_plugin_page_hookname( $plugin_page, $parent_page )`.
pub(crate) fn get_plugin_page_hookname(
    plugin_page: &str,
    parent_page: &str,
) -> Result<String, NativeError> {
    let parent = get_admin_page_parent(parent_page)?;
    let hooks = global_items("admin_page_hooks");
    let hook = |page: &str| {
        get(&hooks, &key_of_str(page))
            .filter(|v| !matches!(v, Value::Null))
            .map(text_of)
    };
    let page_type = if parent_page.is_empty()
        || parent_page == "0"
        || parent_page == "admin.php"
        || hook(plugin_page).is_some()
    {
        if hook(plugin_page).is_some() {
            "toplevel".to_owned()
        } else {
            hook(&parent).unwrap_or_else(|| "admin".to_owned())
        }
    } else {
        hook(&parent).unwrap_or_else(|| "admin".to_owned())
    };
    Ok(format!(
        "{page_type}_page_{}",
        plugin_page.replace(".php", "")
    ))
}

fn add_action(hookname: &str, callback: &Value) -> Result<(), NativeError> {
    call(
        "add_action",
        &[Value::Str(hookname.to_owned()), callback.clone()],
    )
    .map(|_| ())
}

fn position_wrong(function: &str, version: &str) -> Result<(), NativeError> {
    let message = translate(
        "The seventh parameter passed to %s should be numeric representing menu position.",
    )?
    .replacen("%s", &format!("<code>{function}()</code>"), 1);
    doing_it_wrong(function, &message, version)
}

/// `add_menu_page( $page_title, $menu_title, $capability, $menu_slug, $callback = '', $icon_url = '', $position = null )`.
pub(crate) fn add_menu_page(a: &[Value]) -> Result<Value, NativeError> {
    let (page_title, menu_title, capability) = (arg(a, 0), arg(a, 1), arg(a, 2));
    let callback = arg_or(a, 4, Value::Str(String::new()));
    let icon_url = arg_or(a, 5, Value::Str(String::new()));
    let mut position = arg_or(a, 6, Value::Null);
    let menu_slug = plugin_basename(&arg(a, 3))?;
    let sanitized = call("sanitize_title", std::slice::from_ref(&menu_title))?;
    with_global("admin_page_hooks", |items| {
        set(items, key_of_str(&menu_slug), sanitized)
    });
    let hookname = get_plugin_page_hookname(&menu_slug, "")?;
    if !empty(&callback) && !hookname.is_empty() && current_user_can(&capability)? {
        add_action(&hookname, &callback)?;
    }
    let (icon_url, icon_class) = if empty(&icon_url) {
        (
            Value::Str("dashicons-admin-generic".into()),
            "menu-icon-generic ",
        )
    } else {
        (call("set_url_scheme", &[icon_url])?, "")
    };
    let new_menu = list(vec![
        menu_title.clone(),
        capability,
        Value::Str(menu_slug.clone()),
        page_title,
        Value::Str(format!("menu-top {icon_class}{hookname}")),
        Value::Str(hookname.clone()),
        icon_url,
    ]);
    if !matches!(position, Value::Null) && numeric(&position).is_none() {
        position_wrong("add_menu_page", "6.0.0")?;
        position = Value::Null;
    }
    match numeric(&position) {
        None => with_global("menu", |items| push(items, new_menu)),
        Some(number) => {
            let taken = get(&global_items("menu"), &key_of_str(&text_of(&position))).is_some();
            let key = if taken {
                let md5 = text_of(&call(
                    "md5",
                    &[Value::Str(format!("{menu_slug}{}", text_of(&menu_title)))],
                )?);
                let tail = &md5[md5.len().saturating_sub(4)..];
                let avoider = i64::from_str_radix(tail, 16).unwrap_or(0) as f64 * 0.00001;
                position_key(number + avoider)
            } else {
                key_of_str(&text_of(&position))
            };
            with_global("menu", |items| set(items, key, new_menu));
        }
    }
    with_global("_registered_pages", |items| {
        set(items, key_of_str(&hookname), Value::Bool(true))
    });
    with_global("_parent_pages", |items| {
        set(items, key_of_str(&menu_slug), Value::Bool(false))
    });
    Ok(Value::Str(hookname))
}

/// `add_submenu_page( $parent_slug, $page_title, $menu_title, $capability, $menu_slug, $callback = '', $position = null )`.
pub(crate) fn add_submenu_page(a: &[Value]) -> Result<Value, NativeError> {
    let (page_title, menu_title, capability) = (arg(a, 1), arg(a, 2), arg(a, 3));
    let callback = arg_or(a, 5, Value::Str(String::new()));
    let mut position = arg_or(a, 6, Value::Null);
    let menu_slug = plugin_basename(&arg(a, 4))?;
    let mut parent_slug = plugin_basename(&arg(a, 0))?;
    if let Some(real) = global_get("_wp_real_parent_file", &key_of_str(&parent_slug)) {
        parent_slug = text_of(&real);
    }
    if !current_user_can(&capability)? {
        set_global_2(
            "_wp_submenu_nopriv",
            key_of_str(&parent_slug),
            key_of_str(&menu_slug),
            Value::Bool(true),
        );
        with_global("_wp_nopriv_pages", |items| {
            set(items, key_of_str(&menu_slug), Value::Bool(true))
        });
        return Ok(Value::Bool(false));
    }
    let parent_key = key_of_str(&parent_slug);
    let mut submenu = global_items("submenu");
    let mut items = match get(&submenu, &parent_key) {
        Some(Value::Array(items)) => Some(items.clone()),
        _ => None,
    };
    // A parent's own page becomes its first submenu item, so the menu links to it.
    if items.is_none() && menu_slug != parent_slug {
        for (_, parent_menu) in global_items("menu") {
            let Value::Array(fields) = &parent_menu else {
                continue;
            };
            if item_slug(&parent_menu).as_deref() == Some(parent_slug.as_str())
                && current_user_can(get(fields, &Key::Int(1)).unwrap_or(&Value::Null))?
            {
                let first: Vec<Value> = fields.iter().take(4).map(|(_, v)| v.clone()).collect();
                push(items.get_or_insert_with(Vec::new), list(first));
            }
        }
    }
    let new_item = list(vec![
        menu_title,
        capability,
        Value::Str(menu_slug.clone()),
        page_title,
    ]);
    if !matches!(position, Value::Null) && numeric(&position).is_none() {
        position_wrong("add_submenu_page", "5.3.0")?;
        position = Value::Null;
    }
    let mut items_vec = items.unwrap_or_default();
    let count = items_vec.len() as f64;
    match numeric(&position) {
        Some(p) if !items_vec.is_empty() && p < count => {
            let index = p.max(0.0) as usize;
            if index == 0 {
                items_vec.insert(0, (Key::Int(-1), new_item));
            } else {
                items_vec.insert(index.min(items_vec.len()), (Key::Int(-1), new_item));
            }
            items_vec = php_array::renumber(items_vec);
        }
        _ => push(&mut items_vec, new_item),
    }
    php_array::ksort(&mut items_vec);
    set(&mut submenu, parent_key, Value::Array(items_vec));
    let _ = speedyspec_php::set_global("submenu", &Value::Array(submenu));
    let hookname = get_plugin_page_hookname(&menu_slug, &parent_slug)?;
    if !empty(&callback) && !hookname.is_empty() {
        add_action(&hookname, &callback)?;
    }
    with_global("_registered_pages", |items| {
        set(items, key_of_str(&hookname), Value::Bool(true))
    });
    // Backward compatibility for plugins using add_management_page(): the hook under edit.php works too.
    if parent_slug == "tools.php" {
        let legacy = get_plugin_page_hookname(&menu_slug, "edit.php")?;
        with_global("_registered_pages", |items| {
            set(items, key_of_str(&legacy), Value::Bool(true))
        });
    }
    with_global("_parent_pages", |items| {
        set(items, key_of_str(&menu_slug), Value::Str(parent_slug))
    });
    Ok(Value::Str(hookname))
}

/// `add_{x}_page()`: `add_submenu_page()` under a fixed parent.
pub(crate) fn add_page_under(parent: &str, a: &[Value]) -> Result<Value, NativeError> {
    let mut args = vec![Value::Str(parent.to_owned())];
    args.extend(a.iter().take(6).cloned());
    add_submenu_page(&args)
}

/// `add_users_page()`: under Users for those who may edit users, else under Profile.
pub(crate) fn add_users_page(a: &[Value]) -> Result<Value, NativeError> {
    let parent = if current_user_can(&Value::Str("edit_users".into()))? {
        "users.php"
    } else {
        "profile.php"
    };
    add_page_under(parent, a)
}

/// `remove_menu_page( $menu_slug )`.
pub(crate) fn remove_menu_page(a: &[Value]) -> Result<Value, NativeError> {
    let slug = arg(a, 0);
    Ok(with_global("menu", |items| {
        let key = items
            .iter()
            .find(
                |(_, item)| matches!(item, Value::Array(f) if get(f, &Key::Int(2)) == Some(&slug)),
            )
            .map(|(k, _)| k.clone());
        key.and_then(|k| php_array::remove(items, &k))
            .unwrap_or(Value::Bool(false))
    }))
}

/// `remove_submenu_page( $menu_slug, $submenu_slug )`.
pub(crate) fn remove_submenu_page(a: &[Value]) -> Result<Value, NativeError> {
    let (parent, slug) = (key_of(&arg(a, 0)), arg(a, 1));
    let mut submenu = global_items("submenu");
    let Some(Value::Array(items)) = php_array::get_mut(&mut submenu, &parent) else {
        return Ok(Value::Bool(false));
    };
    let key = items
        .iter()
        .find(|(_, item)| matches!(item, Value::Array(f) if get(f, &Key::Int(2)) == Some(&slug)))
        .map(|(k, _)| k.clone());
    let removed = key.and_then(|k| php_array::remove(items, &k));
    let _ = speedyspec_php::set_global("submenu", &Value::Array(submenu));
    Ok(removed.unwrap_or(Value::Bool(false)))
}

/// `menu_page_url( $menu_slug, $display = true )`.
pub(crate) fn menu_page_url(a: &[Value]) -> Result<Value, NativeError> {
    let slug = text_of(&arg(a, 0));
    let display = truthy(&arg_or(a, 1, Value::Bool(true)));
    let parents = global_items("_parent_pages");
    let url = match get(&parents, &key_of_str(&slug)).filter(|v| !matches!(v, Value::Null)) {
        Some(parent) => {
            let parent_slug = text_of(parent);
            let parent_has_parent =
                get(&parents, &key_of_str(&parent_slug)).is_some_and(|v| !matches!(v, Value::Null));
            let path = if truthy(parent) && !parent_has_parent {
                call(
                    "add_query_arg",
                    &[
                        Value::Str("page".into()),
                        Value::Str(slug.clone()),
                        Value::Str(parent_slug),
                    ],
                )?
            } else {
                Value::Str(format!("admin.php?page={slug}"))
            };
            call("admin_url", &[path])?
        }
        None => Value::Str(String::new()),
    };
    let url = call("esc_url", &[url])?;
    if display {
        call("printf", &[Value::Str("%s".into()), url.clone()])?;
    }
    Ok(url)
}

/// `get_plugin_page_hook( $plugin_page, $parent_page )`.
pub(crate) fn get_plugin_page_hook(a: &[Value]) -> Result<Value, NativeError> {
    let hook = get_plugin_page_hookname(&text_of(&arg(a, 0)), &text_of(&arg(a, 1)))?;
    if truthy(&call("has_action", &[Value::Str(hook.clone())])?) {
        Ok(Value::Str(hook))
    } else {
        Ok(Value::Null)
    }
}
