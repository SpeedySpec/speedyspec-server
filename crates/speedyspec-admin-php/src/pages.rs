//! `register_admin_page()` and its companions, as the detached admin's `wp-includes/admin/pages.php` defines them:
//! the same arguments, checks, `_doing_it_wrong()` messages and return values, over the Rust page registry.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use speedyspec_admin::MemoryPageRegistry;
use speedyspec_admin_contracts::{
    AdminContext, AdminPage, AdminPath, ComponentId, ComponentReplacement, ContractId, HelpTab,
    MenuPlacement, PageData, PageRegistry, SlotModule,
};
use speedyspec_hooks::{Key, Value};
use speedyspec_php::Callable;
use speedyspec_php::native::NativeError;

use crate::callables::{PhpCapabilityFilter, PhpPageData, PhpScreenCallback, RequestObject};
use crate::php_array::{get, key_text};
use crate::wp::{
    doing_it_wrong, empty, esc_html, is_callable, is_string, php_bytes, php_int, php_string,
    text_of, translate,
};

const VERSION: &str = "7.3.0";

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

/// `$args[$key]` when `$args` is an array and the key is set (not `null`), as `isset()` reads it.
fn field<'a>(args: &'a [(Key, Value)], key: &str) -> Option<&'a Value> {
    get(args, &Key::Str(key.to_owned())).filter(|v| !matches!(v, Value::Null))
}

/// A non-empty string, as `! empty( $v ) && is_string( $v )` checks it.
fn nonempty_string(value: Option<&Value>) -> Option<String> {
    value.filter(|v| is_string(v) && !empty(v)).map(text_of)
}

fn wrong(function: &str, message: &str) -> Result<Value, NativeError> {
    doing_it_wrong(function, &translate(message)?, VERSION)?;
    Ok(Value::Bool(false))
}

/// A message with `%s` (or `%1$s`, `%2$s`) replaced, as `sprintf()` does for these strings.
fn sprintf(format: &str, values: &[&str]) -> String {
    let mut out = format.to_owned();
    for (i, value) in values.iter().enumerate() {
        out = out.replace(&format!("%{}$s", i + 1), value);
    }
    if let Some(first) = values.first() {
        out = out.replacen("%s", first, 1);
    }
    out
}

fn wrong_with(function: &str, message: &str, values: &[&str]) -> Result<Value, NativeError> {
    doing_it_wrong(function, &sprintf(&translate(message)?, values), VERSION)?;
    Ok(Value::Bool(false))
}

fn strings(value: &Value) -> Option<Vec<String>> {
    let Value::Array(items) = value else {
        return None;
    };
    items
        .iter()
        .map(|(_, v)| (is_string(v) && !text_of(v).is_empty()).then(|| text_of(v)))
        .collect()
}

/// The paths whose page data a Rust registrar gave this request (R12): a core page's data is registered from Rust as
/// a `PageData::Source`, and PHP still registers the page itself (title, capability, help, screen callbacks) without a
/// `data_callback`. Such a registration keeps the Rust data; one that brings a `data_callback` replaces it, so a
/// plugin can override it.
#[derive(Default)]
pub(crate) struct RustPageData(RefCell<HashSet<AdminPath>>);

impl RustPageData {
    /// Notes the pages with data that the registrars left in `pages`, as the request starts.
    pub(crate) fn remember(&self, pages: &MemoryPageRegistry) {
        let mut paths = self.0.borrow_mut();
        paths.clear();
        paths.extend(
            pages
                .pages()
                .into_iter()
                .filter(|page| !matches!(page.data, PageData::None))
                .map(|page| page.path),
        );
    }

    /// Whether a page the registrars gave data still has it as a [`PageData::Source`].
    pub(crate) fn has_source(&self, pages: &MemoryPageRegistry) -> bool {
        self.0.borrow().iter().any(|path| {
            matches!(
                pages.get(path).map(|page| page.data),
                Some(PageData::Source(_))
            )
        })
    }

    /// Forgets every path (the request ended).
    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    /// The data a PHP registration of `path` without a `data_callback` keeps: the Rust data of the page registered
    /// there, `None` when its data is not Rust's.
    fn kept(&self, pages: &MemoryPageRegistry, path: &AdminPath) -> Option<PageData> {
        if !self.0.borrow().contains(path) {
            return None;
        }
        pages.get(path).map(|page| page.data)
    }

    /// The page at `path` no longer has Rust's data: PHP replaced it, or unregistered the page.
    fn forget(&self, path: &AdminPath) {
        self.0.borrow_mut().remove(path);
    }
}

/// `register_admin_page( $path, $args )`. A page registered from Rust keeps its data when this registration brings
/// no `data_callback` (the key missing or `null`), see [`RustPageData`].
pub(crate) fn register_admin_page(
    pages: &Rc<MemoryPageRegistry>,
    rust_data: &RustPageData,
    request_object: &RequestObject,
    a: &[Value],
) -> Result<Value, NativeError> {
    const F: &str = "register_admin_page";
    let path = arg(a, 0);
    if !is_string(&path) || text_of(&path).is_empty() {
        return wrong(F, "Admin page path must be a non-empty string.");
    }
    let path_text = text_of(&path);
    let Value::Array(args) = arg(a, 1) else {
        return wrong(F, "Admin page arguments must be an array.");
    };
    for required in ["title", "capability", "component"] {
        if nonempty_string(get(&args, &Key::Str(required.into()))).is_none() {
            return wrong_with(
                F,
                "Admin page argument %s is required and must be a string.",
                &[&format!("<code>{required}</code>")],
            );
        }
    }
    let field_text = |k: &str| nonempty_string(get(&args, &Key::Str(k.into()))).unwrap_or_default();
    let (title, capability, component) = (
        field_text("title"),
        field_text("capability"),
        field_text("component"),
    );
    let module = nonempty_string(get(&args, &Key::Str("module".into())));
    if !component.starts_with("core/") && module.is_none() {
        return wrong_with(
            F,
            "Admin page argument %1$s is required unless the component starts with %2$s.",
            &["<code>module</code>", "<code>core/</code>"],
        );
    }
    let menu = field(&args, "menu");
    if menu.is_some_and(|m| !matches!(m, Value::Array(_))) {
        return wrong(F, "Admin page argument <code>menu</code> must be an array.");
    }
    let text_domains = match field(&args, "text_domains") {
        None => vec!["default".to_owned()],
        Some(v) => match strings(v).filter(|d| !d.is_empty()) {
            Some(domains) => domains,
            None => {
                return wrong(
                    F,
                    "Admin page argument <code>text_domains</code> must be an array of strings.",
                );
            }
        },
    };
    let script_translations = match field(&args, "script_translations") {
        None => Vec::new(),
        Some(v) => match strings(v) {
            Some(handles) => handles,
            None => {
                return wrong(
                    F,
                    "Admin page argument <code>script_translations</code> must be an array of script handles.",
                );
            }
        },
    };
    let parts = match field(&args, "parts") {
        None => Vec::new(),
        Some(v) => match strings(v).and_then(|p| {
            p.iter()
                .map(|id| ContractId::new(id).ok())
                .collect::<Option<Vec<_>>>()
        }) {
            Some(parts) => parts,
            None => {
                return wrong(
                    F,
                    "Admin page argument <code>parts</code> must be an array of contract ids of the form <code>namespace/name</code>.",
                );
            }
        },
    };
    let Ok(component_id) = ComponentId::new(&component) else {
        return wrong_with(
            F,
            "Admin page argument %s is required and must be a string.",
            &["<code>component</code>"],
        );
    };
    let Ok(admin_path) = AdminPath::new(&path_text) else {
        return wrong(F, "Admin page path must be a non-empty string.");
    };
    for other in pages.pages() {
        if other.path != admin_path
            && parts
                .iter()
                .any(|part| part.as_str() == other.component.as_str())
        {
            return wrong_with(
                F,
                "Admin page argument <code>parts</code> lists %s, the component of another admin page.",
                &[&format!(
                    "<code>{}</code>",
                    esc_html(other.component.as_str())?
                )],
            );
        }
    }
    for other in pages.pages() {
        if other.path != admin_path
            && other
                .parts
                .iter()
                .any(|part| part.as_str() == component_id.as_str())
        {
            return wrong_with(
                F,
                "Admin page component %1$s is a part of the admin page %2$s.",
                &[
                    &format!("<code>{}</code>", esc_html(&component)?),
                    &format!("<code>{}</code>", esc_html(other.path.as_str())?),
                ],
            );
        }
    }
    let data = match field(&args, "data_callback") {
        None => rust_data.kept(pages, &admin_path).unwrap_or(PageData::None),
        Some(callback) if is_callable(callback)? => PageData::Source(Rc::new(PhpPageData::new(
            Callable::new(callback.clone()),
            request_object.clone(),
        ))),
        Some(_) => {
            return wrong(
                F,
                "Admin page argument <code>data_callback</code> must be callable.",
            );
        }
    };
    for hook in [
        "capability_callback",
        "screen_setup",
        "screen_scripts",
        "screen_render",
    ] {
        if let Some(callback) = field(&args, hook)
            && !is_callable(callback)?
        {
            return wrong_with(
                F,
                "Admin page argument %s must be callable.",
                &[&format!("<code>{hook}</code>")],
            );
        }
    }
    let screen_callback = |hook: &'static str| {
        field(&args, hook).map(|c| {
            Rc::new(PhpScreenCallback {
                callback: Callable::new(c.clone()),
                hook,
            }) as Rc<dyn speedyspec_admin_contracts::ScreenCallback>
        })
    };
    let (screen_setup, screen_scripts, screen_render) = (
        screen_callback("screen_setup"),
        screen_callback("screen_scripts"),
        screen_callback("screen_render"),
    );
    let capability_filter = field(&args, "capability_callback").map(|c| {
        Rc::new(PhpCapabilityFilter(Callable::new(c.clone())))
            as Rc<dyn speedyspec_admin_contracts::PageCapabilityFilter>
    });
    let menu_current = match field(&args, "menu_current") {
        None => None,
        Some(v) if is_string(v) && !text_of(v).is_empty() => AdminPath::new(&text_of(v)).ok(),
        Some(_) => {
            return wrong(
                F,
                "Admin page argument <code>menu_current</code> must be a non-empty string.",
            );
        }
    };
    let legacy_queries = match field(&args, "legacy_queries") {
        None => Vec::new(),
        Some(Value::Array(queries)) => {
            let mut out = Vec::new();
            for (key, value) in queries {
                let valid_key = matches!(key, Key::Str(k) if !k.is_empty() && !k.chars().any(|c| c == '.' || c.is_whitespace()));
                let valid_value = matches!(value, Value::Null) || is_string(value);
                if !valid_key || !valid_value {
                    return wrong(
                        F,
                        "Admin page argument <code>legacy_queries</code> must map query keys, without dots or whitespace, to a string or null.",
                    );
                }
                out.push((
                    key_text(key),
                    (!matches!(value, Value::Null)).then(|| text_of(value)),
                ));
            }
            out
        }
        Some(_) => {
            return wrong(
                F,
                "Admin page argument <code>legacy_queries</code> must map query keys, without dots or whitespace, to a string or null.",
            );
        }
    };
    let menu = match menu {
        Some(Value::Array(m)) if !m.is_empty() => Some(MenuPlacement {
            parent: field(m, "parent").and_then(|p| AdminPath::new(&text_of(p)).ok()),
            label: field(m, "label").filter(|l| is_string(l)).map(text_of),
            icon: field(m, "icon").map(text_of).filter(|i| !i.is_empty()),
            // `is_int( $menu['position'] )`: a float or a numeric string is no position.
            position: match field(m, "position") {
                Some(Value::Int(position)) => Some(*position as f64),
                _ => None,
            },
            current: menu_current.clone(),
        }),
        _ => None,
    };
    let page = AdminPage {
        path: admin_path,
        title,
        capability,
        capability_filter,
        component: component_id,
        module,
        menu,
        menu_current,
        text_domains,
        script_translations,
        parts,
        data,
        writes: Vec::new(),
        legacy_queries,
        screen_setup,
        screen_scripts,
        screen_render,
    };
    let path = page.path.clone();
    let replaces_rust_data = field(&args, "data_callback").is_some();
    let registered = pages.register(page).is_ok();
    if registered && replaces_rust_data {
        rust_data.forget(&path);
    }
    Ok(Value::Bool(registered))
}

/// `unregister_admin_page( $path )`.
pub(crate) fn unregister_admin_page(
    pages: &Rc<MemoryPageRegistry>,
    rust_data: &RustPageData,
    a: &[Value],
) -> Result<Value, NativeError> {
    let Ok(path) = AdminPath::new(&text_of(&arg(a, 0))) else {
        return Ok(Value::Bool(false));
    };
    let unregistered = pages.unregister(&path);
    if unregistered {
        rust_data.forget(&path);
    }
    Ok(Value::Bool(unregistered))
}

/// The `wp_admin_core_page_data_callback` callback (`$callback, $path, $context`), added on a request whose registrars
/// gave a page Rust data: `null` for a site page whose data a registrar gave as a [`PageData::Source`] this
/// request, so WordPress registers the page without its PHP `data_callback` and the Rust data stays (see
/// [`RustPageData`]); `$callback` unchanged for every other page and every network page.
pub(crate) const CORE_PAGE_DATA_FILTER: &str = "_ss_admin_core_page_data_callback";

/// `_ss_admin_core_page_data_callback( $callback, $path, $context )`, see [`CORE_PAGE_DATA_FILTER`].
pub(crate) fn core_page_data_callback(
    pages: &MemoryPageRegistry,
    rust_data: &RustPageData,
    a: &[Value],
) -> Result<Value, NativeError> {
    let (callback, path, context) = (arg(a, 0), arg(a, 1), arg(a, 2));
    if !(is_string(&context) && text_of(&context) == "site") || !is_string(&path) {
        return Ok(callback);
    }
    let Ok(path) = AdminPath::new(&text_of(&path)) else {
        return Ok(callback);
    };
    Ok(match rust_data.kept(pages, &path) {
        Some(PageData::Source(_)) => Value::Null,
        _ => callback,
    })
}

/// Puts [`CORE_PAGE_DATA_FILTER`] on `wp_admin_core_page_data_callback`, taking its three arguments.
pub(crate) fn keep_rust_core_page_data() {
    if !crate::wp::call("function_exists", &[Value::Str("add_filter".into())])
        .is_ok_and(|v| crate::wp::truthy(&v))
    {
        return;
    }
    let _ = crate::wp::call(
        "add_filter",
        &[
            Value::Str("wp_admin_core_page_data_callback".into()),
            Value::Str(CORE_PAGE_DATA_FILTER.into()),
            Value::Int(10),
            Value::Int(3),
        ],
    );
}

/// `register_admin_component_replacement( $contract_id, $module, $args = array() )`.
pub(crate) fn register_replacement(
    pages: &Rc<MemoryPageRegistry>,
    a: &[Value],
) -> Result<Value, NativeError> {
    const F: &str = "register_admin_component_replacement";
    let (contract, module) = (arg(a, 0), arg(a, 1));
    if !is_string(&contract)
        || text_of(&contract).is_empty()
        || !is_string(&module)
        || text_of(&module).is_empty()
    {
        return wrong(F, "Contract id and module must be non-empty strings.");
    }
    let args = match arg(a, 2) {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    let Some(implements) = nonempty_string(get(&args, &Key::Str("implements".into()))) else {
        return wrong_with(
            F,
            "Argument %s is required and must be a string.",
            &["<code>implements</code>"],
        );
    };
    let Ok(contract) = ComponentId::new(&text_of(&contract)) else {
        return wrong(F, "Contract id and module must be non-empty strings.");
    };
    let priority = field(&args, "priority").map_or(10, php_int);
    pages.add_replacement(ComponentReplacement {
        contract,
        module: text_of(&module),
        implements,
        priority,
    });
    Ok(Value::Bool(true))
}

/// `register_admin_slot_module( $contract_id, $slot, $module, $priority = 10 )`.
pub(crate) fn register_slot_module(
    pages: &Rc<MemoryPageRegistry>,
    a: &[Value],
) -> Result<Value, NativeError> {
    const F: &str = "register_admin_slot_module";
    let (contract, slot, module) = (arg(a, 0), arg(a, 1), arg(a, 2));
    let ok = |v: &Value| is_string(v) && !text_of(v).is_empty();
    if !ok(&contract) || !ok(&slot) || !ok(&module) {
        return wrong(F, "Contract id, slot and module must be non-empty strings.");
    }
    let Ok(contract) = ContractId::new(&text_of(&contract)) else {
        return wrong(F, "Contract id, slot and module must be non-empty strings.");
    };
    let priority = a.get(3).map_or(10, php_int);
    pages.add_slot_module(SlotModule {
        contract,
        slot: text_of(&slot),
        module: text_of(&module),
        priority,
    });
    Ok(Value::Bool(true))
}

fn help_context(value: &Value) -> Option<AdminContext> {
    match text_of(value).as_str() {
        "site" if is_string(value) => Some(AdminContext::Site),
        "network" if is_string(value) => Some(AdminContext::Network),
        "user" if is_string(value) => Some(AdminContext::User),
        _ => None,
    }
}

fn context_name(context: AdminContext) -> &'static str {
    match context {
        AdminContext::Site => "site",
        AdminContext::Network => "network",
        AdminContext::User => "user",
    }
}

/// `_wp_admin_help_path()`: a `network/` or `user/` path without its area, when the context matches it.
fn help_path(
    path: &str,
    context: AdminContext,
    function: &str,
) -> Result<Option<AdminPath>, NativeError> {
    for area in ["network", "user"] {
        let Some(rest) = path.strip_prefix(&format!("{area}/")) else {
            continue;
        };
        if area != context_name(context) {
            wrong_with(
                function,
                "The path %1$s names another admin area than the context %2$s.",
                &[
                    &format!("<code>{}</code>", esc_html(path)?),
                    &format!("<code>{}</code>", esc_html(context_name(context))?),
                ],
            )?;
            return Ok(None);
        }
        if rest.is_empty() {
            wrong(function, "Admin page path must be a non-empty string.")?;
            return Ok(None);
        }
        return Ok(AdminPath::new(rest).ok());
    }
    Ok(AdminPath::new(path).ok())
}

fn sanitize_html_class(id: &str) -> Result<String, NativeError> {
    Ok(text_of(&crate::wp::call(
        "sanitize_html_class",
        &[Value::Str(id.to_owned())],
    )?))
}

/// `register_admin_help_tab( string $path, array $args ): bool`.
pub(crate) fn register_help_tab(
    pages: &Rc<MemoryPageRegistry>,
    a: &[Value],
) -> Result<Value, NativeError> {
    const F: &str = "register_admin_help_tab";
    let path = text_of(&arg(a, 0));
    if path.is_empty() {
        return wrong(F, "Admin page path must be a non-empty string.");
    }
    let args = match arg(a, 1) {
        Value::Array(items) => items,
        _ => Vec::new(),
    };
    for required in ["id", "title"] {
        if nonempty_string(get(&args, &Key::Str(required.into()))).is_none() {
            return wrong_with(
                F,
                "Help tab argument %s is required and must be a string.",
                &[&format!("<code>{required}</code>")],
            );
        }
    }
    let id = sanitize_html_class(&text_of(field(&args, "id").unwrap_or(&Value::Null)))?;
    if id.is_empty() {
        return wrong(
            F,
            "Help tab argument <code>id</code> must have a character allowed in an HTML class.",
        );
    }
    let Some(context) = help_context(field(&args, "context").unwrap_or(&Value::Str("site".into())))
    else {
        return wrong(
            F,
            "Help tab argument <code>context</code> must be site, network or user.",
        );
    };
    let Some(path) = help_path(&path, context, F)? else {
        return Ok(Value::Bool(false));
    };
    let content = field(&args, "content")
        .filter(|c| is_string(c))
        .map(text_of)
        .unwrap_or_default();
    // wp_parse_args() keeps a given null, and (int) makes it, or text that is no number, 0.
    let priority = get(&args, &Key::Str("priority".into())).map_or(10, php_int);
    let title = text_of(field(&args, "title").unwrap_or(&Value::Null));
    let tab = HelpTab {
        id: id.clone(),
        title,
        content,
        priority,
        context,
    };
    if pages.add_help_tab(&path, tab) {
        return Ok(Value::Bool(true));
    }
    wrong_with(
        F,
        "A help tab with the id %1$s is already registered for %2$s.",
        &[
            &format!("<code>{}</code>", esc_html(&id)?),
            &format!("<code>{}</code>", esc_html(path.as_str())?),
        ],
    )
}

/// `unregister_admin_help_tab( string $path, string $id, string $context = 'site' ): bool`.
pub(crate) fn unregister_help_tab(
    pages: &Rc<MemoryPageRegistry>,
    a: &[Value],
) -> Result<Value, NativeError> {
    let context = a.get(2).cloned().unwrap_or(Value::Str("site".into()));
    let Some(context) = help_context(&context) else {
        return Ok(Value::Bool(false));
    };
    let Some(path) = help_path(&text_of(&arg(a, 0)), context, "unregister_admin_help_tab")? else {
        return Ok(Value::Bool(false));
    };
    let id = sanitize_html_class(&text_of(&arg(a, 1)))?;
    Ok(Value::Bool(pages.remove_help_tab(&path, &id, context)))
}

/// `register_admin_help_sidebar( string $path, string $content, string $context = 'site' ): void`.
pub(crate) fn register_help_sidebar(
    pages: &Rc<MemoryPageRegistry>,
    a: &[Value],
) -> Result<Value, NativeError> {
    const F: &str = "register_admin_help_sidebar";
    let path = text_of(&arg(a, 0));
    let context = help_context(&a.get(2).cloned().unwrap_or(Value::Str("site".into())));
    let Some(context) = context.filter(|_| !path.is_empty()) else {
        wrong(
            F,
            "Admin page path must be a non-empty string, and the context site, network or user.",
        )?;
        return Ok(Value::Null);
    };
    if let Some(path) = help_path(&path, context, F)? {
        pages.set_help_sidebar(&path, text_of(&arg(a, 1)), context);
    }
    Ok(Value::Null)
}

/// `admin_url()` and `wp_validate_redirect()` from PHP. The first exception one of them throws is kept, to be
/// rethrown once the target is worked out.
struct PhpRedirectHelpers {
    failure: RefCell<Option<NativeError>>,
}

impl PhpRedirectHelpers {
    fn call(&self, name: &str, args: &[Value]) -> Vec<u8> {
        if self.failure.borrow().is_some() {
            return Vec::new();
        }
        match crate::wp::call(name, args) {
            Ok(value) => php_bytes(&value),
            Err(error) => {
                *self.failure.borrow_mut() = Some(error);
                Vec::new()
            }
        }
    }
}

impl speedyspec_admin::ByteRedirectHelpers for PhpRedirectHelpers {
    fn admin_url(&self) -> Vec<u8> {
        self.call("admin_url", &[])
    }

    fn validate_redirect(&self, url: &[u8]) -> Vec<u8> {
        self.call(
            "wp_validate_redirect",
            &[php_string(url.to_vec()), Value::Str(String::new())],
        )
    }
}

/// `wp_admin_redirect_target( string $url, string $fallback ): array`: `['redirect' => ?string, 'location' =>
/// ?string]`, byte for byte as WordPress gives it; see [`speedyspec_admin::redirect_target_bytes`].
pub(crate) fn wp_admin_redirect_target(args: &[Value]) -> Result<Value, NativeError> {
    let url = php_bytes(&arg(args, 0));
    let fallback = php_bytes(&arg(args, 1));
    let helpers = PhpRedirectHelpers {
        failure: RefCell::new(None),
    };
    let target = speedyspec_admin::redirect_target_bytes(&url, &fallback, &helpers);
    if let Some(error) = helpers.failure.into_inner() {
        return Err(error);
    }
    let text = |t: Option<Vec<u8>>| t.map_or(Value::Null, php_string);
    Ok(Value::Array(vec![
        (Key::Str("redirect".into()), text(target.redirect)),
        (Key::Str("location".into()), text(target.location)),
    ]))
}
