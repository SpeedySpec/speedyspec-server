//! `GET ss-admin-api/v1/router` (operation `ss-admin-api/router`): what the detached admin needs to start
//! (`WP_REST_Admin_Router_Controller::get_item()`): the menu, the script modules it may load, the component
//! replacements and slot modules plugins registered, the router's version, the user's locale and, for a requested
//! `path`, the page to render.
//!
//! The page is resolved in the reference's order (`get_page()`): the admin area must exist; a registered page wins,
//! checked with its capability (refused with the classic screen's own message, from `admin_page_access_denied`),
//! with its data, help and current menu item; then an importer screen; then a classic screen the classic menu lets
//! the user open (`core/legacy`, Ruling R1 for plugin pages); else 404.
//!
//! The manifest adds `features` (Ruling R15): `journal` while the journal's route is registered, and `live` while
//! the live transports' route is registered (the admin API app registers it), so a client knows it may replay
//! offline changes or open a live session.
//!
//! Patterns: Ports and Adapters (every read goes through [`ShellPorts`]); Composite (the menu tree, built by
//! [`MenuBuilder`]).

use std::rc::Rc;

use indexmap::IndexMap;
use speedyspec_admin::{MenuBuilder, safe_admin_path};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminReply, Interrupted, MenuTree, PageData,
    PlainRouteHandler, RouteHandler, RouteName, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::UserId;

use crate::errors::{checked, error, error_reply, internal, invalid_params, not_logged_in};
use crate::importer::{Importer, importer_screen};
use crate::imports::imports;
use crate::legacy::{empty_map, legacy_page, resolve_legacy};
use crate::router_version::{fingerprint, refresh_router_version, router_version};
use crate::session::{caller, name_and_avatar, param};
use crate::value::{hook_int, hook_value};
use crate::{DataExitAnswer, PortsFactory, ShellPorts};

/// The handler of `ss-admin-api/router`.
pub(crate) struct Router {
    pub ports: PortsFactory,
}

impl PlainRouteHandler for Router {
    fn handle(&self, call: &AdminCall) -> Result<AdminReply, AdminError> {
        let ports = (self.ports)();
        let answer = get_item(&ports, call);
        checked(&ports, answer)
    }
}

/// A registered page's capability, its `capability_callback` applied (`_wp_admin_page_capability()`).
pub(crate) fn page_capability(page: &AdminPage) -> String {
    match &page.capability_filter {
        Some(filter) => filter.capability(&page.capability),
        None => page.capability.clone(),
    }
}

/// The route's checked arguments.
pub(crate) struct Args {
    /// `None`: no `path` was given, so the answer has no page.
    pub(crate) path: Option<String>,
    pub(crate) context: AdminContext,
}

/// The route's arguments, as `WP_REST_Request::has_valid_params()` checks them: `path` (string) and `context`
/// (`site`, `network` or `user`; default `site`). A refused request's answer is the error.
pub(crate) fn check_args(ports: &ShellPorts, call: &AdminCall) -> Result<Args, AdminReply> {
    let not_of_type = |name: &str| {
        ports
            .helpers
            .translate("%1$s is not of type %2$s.")
            .replacen("%1$s", name, 1)
            .replacen("%2$s", "string", 1)
    };
    let mut invalid: Vec<(&str, &str, String)> = Vec::new();
    // `has_param()` is true for a null too, which `(string)` makes empty.
    let path = match param(call, "path") {
        None => None,
        Some(Value::Null) => Some(String::new()),
        Some(Value::String(path)) => Some(path.clone()),
        Some(_) => {
            invalid.push(("path", "rest_invalid_type", not_of_type("path")));
            None
        }
    };
    let context = match param(call, "context") {
        None | Some(Value::Null) => AdminContext::Site,
        Some(Value::String(name)) => AdminContext::parse(name).unwrap_or_else(|| {
            let why = ports
                .helpers
                .translate("%1$s is not one of %2$l.")
                .replacen("%1$s", "context", 1)
                .replacen("%2$l", "site, network, and user", 1);
            invalid.push(("context", "rest_not_in_enum", why));
            AdminContext::Site
        }),
        Some(_) => {
            invalid.push(("context", "rest_invalid_type", not_of_type("context")));
            AdminContext::Site
        }
    };
    if !invalid.is_empty() {
        return Err(invalid_params(ports, &invalid));
    }
    Ok(Args { path, context })
}

/// What the manifest is built from, kept for the answer (and for the answer of a data callback that exits).
struct Base {
    user: UserId,
    pages: Vec<AdminPage>,
    tree: MenuTree,
    replacements: Value,
    slots: Value,
    /// The structure's fingerprint, which a read-only request's version is derived from.
    fingerprint: String,
}

impl Base {
    /// The whole answer: the manifest, with `page` when one was requested, and `unavailable` when an area was.
    fn answer(&self, ports: &ShellPorts, page: Option<Value>) -> Result<Value, AdminError> {
        let mut unavailable = Vec::new();
        let mut body = self.manifest(ports, &mut unavailable)?;
        if let (Value::Map(fields), Some(page)) = (&mut body, page) {
            fields.insert("page".to_owned(), page);
        }
        Ok(finish(body, &unavailable))
    }

    /// The manifest without its page: `apiVersion`, `version`, `locale`, `user`, `homeUrl`, `importMap`, `menu`,
    /// `replacements`, `slots` and `features`, read in the reference's order (after the page).
    fn manifest(
        &self,
        ports: &ShellPorts,
        unavailable: &mut Vec<&'static str>,
    ) -> Result<Value, AdminError> {
        let user = self.user;
        let version = router_version(ports, &self.fingerprint)?;
        let code = match &ports.profiles {
            Some(profiles) => profiles.user_locale(user).map_err(|_| internal(ports))?,
            None => String::new(),
        };
        let option = |name: &str| {
            ports
                .options
                .get_option(name, None)
                .map_err(|_| internal(ports))
        };
        let locale = Value::map([
            ("code", Value::from(code)),
            (
                "dir",
                Value::from(if ports.helpers.is_rtl() { "rtl" } else { "ltr" }),
            ),
            ("timezone", Value::from(ports.helpers.timezone_string())),
            ("dateFormat", hook_value(&option("date_format")?)),
            ("timeFormat", hook_value(&option("time_format")?)),
            (
                "startOfWeek",
                Value::Int(hook_int(&option("start_of_week")?)),
            ),
        ]);
        let (name, avatar) = name_and_avatar(ports, user, unavailable)?;
        let home = ports.helpers.home_url("/");
        let imports = imports(
            ports,
            user.0 as u64,
            &self.pages,
            &self.replacements,
            &self.slots,
        )
        .unwrap_or_else(|| {
            unavailable.push("scripts");
            empty_map()
        });
        Ok(Value::map([
            ("apiVersion", Value::Int(1)),
            ("version", Value::from(version)),
            ("locale", locale),
            (
                "user",
                Value::map([
                    ("id", Value::Int(user.0)),
                    ("name", Value::from(name)),
                    ("avatar", Value::from(avatar)),
                ]),
            ),
            ("homeUrl", Value::from(home)),
            ("importMap", Value::map([("imports", imports)])),
            ("menu", self.tree.to_value()),
            ("replacements", self.replacements.clone()),
            ("slots", self.slots.clone()),
            ("features", features(ports)),
        ]))
    }
}

/// The manifest's `features`, read from the route registry: `journal` while `ss-admin-api/journal` is registered,
/// `live` while the live route is.
fn features(ports: &ShellPorts) -> Value {
    use speedyspec_live_contracts::routes::{LIVE_FEATURE, LIVE_ROUTE};
    let routes = ports.routes.routes();
    let registered = |name: &str| routes.iter().any(|route| route.name.as_str() == name);
    let mut features = Vec::new();
    if registered("ss-admin-api/journal") {
        features.push(Value::from("journal"));
    }
    if registered(LIVE_ROUTE) {
        features.push(Value::from(LIVE_FEATURE));
    }
    Value::List(features)
}

/// `get_item()`: the menu tree, the version refreshed, the page resolved (its plugin code runs here), then the
/// manifest, in the reference's order. A refused or missing page answers before the manifest is read.
fn get_item(ports: &ShellPorts, call: &AdminCall) -> Result<AdminReply, AdminError> {
    let args = match check_args(ports, call) {
        Ok(args) => args,
        Err(reply) => return Ok(reply),
    };
    let Some(user) = caller(call) else {
        return Err(not_logged_in(ports));
    };
    let pages = ports.pages.pages();
    let tree = MenuBuilder::new(vec![ports.menu.clone()], ports.identity.clone())
        .with_pages(ports.pages.clone())
        .build(Some(user.0 as u64))?;
    let replacements = winning_replacements(ports);
    let slots = slot_modules(ports);
    // `_wp_admin_current_context()`: an API request is never the network or user admin.
    let fingerprint = fingerprint(&pages, &replacements, &slots);
    refresh_router_version(ports, &fingerprint, AdminContext::Site)?;
    let base = Rc::new(Base {
        user,
        pages,
        tree,
        replacements,
        slots,
        fingerprint,
    });
    let page = match args.path {
        None => None,
        Some(path) => match page(ports, call, &path, args.context, &base)? {
            Answer::Page(page) => Some(page),
            Answer::Reply(reply) => return Ok(reply),
        },
    };
    Ok(AdminReply::ok(base.answer(ports, page)?))
}

/// `body` with the areas that were not available, when any.
fn finish(body: Value, unavailable: &[&str]) -> Value {
    if unavailable.is_empty() {
        body
    } else {
        with_unavailable(body, unavailable)
    }
}

/// `WP_Admin_Page_Registry::get_replacements()`: per contract (in the order first registered), the replacement with
/// the highest priority, a later one winning a tie: `{module, implements, priority}`.
fn winning_replacements(ports: &ShellPorts) -> Value {
    let mut winners: IndexMap<String, (i64, Value)> = IndexMap::new();
    for replacement in ports.pages.replacements() {
        let entry = Value::map([
            ("module", Value::from(replacement.module.as_str())),
            ("implements", Value::from(replacement.implements.as_str())),
            ("priority", Value::Int(replacement.priority)),
        ]);
        let contract = replacement.contract.as_str().to_owned();
        match winners.get_mut(&contract) {
            Some(winner) if replacement.priority < winner.0 => {}
            Some(winner) => *winner = (replacement.priority, entry),
            None => {
                winners.insert(contract, (replacement.priority, entry));
            }
        }
    }
    Value::Map(winners.into_iter().map(|(k, (_, v))| (k, v)).collect())
}

/// `WP_Admin_Page_Registry::get_slot_modules()`: contract => slot => `[{module, priority}]`, by priority then
/// registration.
fn slot_modules(ports: &ShellPorts) -> Value {
    let mut contracts: IndexMap<String, IndexMap<String, Vec<(i64, String)>>> = IndexMap::new();
    for module in ports.pages.slot_modules() {
        contracts
            .entry(module.contract.as_str().to_owned())
            .or_default()
            .entry(module.slot.clone())
            .or_default()
            .push((module.priority, module.module.clone()));
    }
    Value::Map(
        contracts
            .into_iter()
            .map(|(contract, slots)| {
                let slots = slots
                    .into_iter()
                    .map(|(slot, mut entries)| {
                        // A stable sort keeps registration order within a priority.
                        entries.sort_by_key(|(priority, _)| *priority);
                        let entries = entries
                            .into_iter()
                            .map(|(priority, module)| {
                                Value::map([
                                    ("module", Value::from(module)),
                                    ("priority", Value::Int(priority)),
                                ])
                            })
                            .collect();
                        (slot, Value::List(entries))
                    })
                    .collect();
                (contract, Value::Map(slots))
            })
            .collect(),
    )
}

/// What the requested page answers: the manifest's `page`, or an answer of its own (an error with data of its own,
/// such as the refusal's `markup`).
enum Answer {
    Page(Value),
    Reply(AdminReply),
}

/// `rest_admin_page_not_found`, 404.
pub(crate) fn not_found(ports: &ShellPorts) -> AdminError {
    error(
        "rest_admin_page_not_found",
        ports.helpers.translate("The admin page does not exist."),
        404,
    )
}

/// `_wp_admin_area_exists()`: the network and user admins exist only on multisite.
pub(crate) fn area_exists(ports: &ShellPorts, context: AdminContext) -> bool {
    context == AdminContext::Site || ports.multisite
}

/// `_wp_admin_area_path()`: the path relative to `wp-admin/`, with its area's prefix; the empty path is the area's
/// dashboard.
pub(crate) fn area_path(path: &str, context: AdminContext) -> String {
    let path = if path.is_empty() { "index.php" } else { path };
    match context {
        AdminContext::Site => path.to_owned(),
        AdminContext::Network | AdminContext::User => {
            let prefix = format!("{}/", context.as_str());
            if path.starts_with(&prefix) {
                path.to_owned()
            } else {
                format!("{prefix}{path}")
            }
        }
    }
}

/// `get_page()`.
fn page(
    ports: &ShellPorts,
    call: &AdminCall,
    path: &str,
    context: AdminContext,
    base: &Rc<Base>,
) -> Result<Answer, AdminError> {
    let path = if path.is_empty() { "index.php" } else { path };
    if !area_exists(ports, context) {
        return Err(not_found(ports));
    }
    let lookup = area_path(path, context);
    if let Some(native) = ports.pages.find(&lookup) {
        let request = PageRequest {
            call,
            path,
            lookup: &lookup,
            context,
        };
        return Ok(native_page(ports, &request, native, base));
    }
    let importer = match context {
        AdminContext::Site => importer_screen(ports, &lookup),
        _ => None,
    };
    let legacy = match importer {
        Some(Importer::Refused(reply)) => return Ok(Answer::Reply(reply)),
        Some(Importer::Unsafe) => return Err(not_found(ports)),
        Some(Importer::Redirect(to)) => {
            return Ok(Answer::Page(Value::map([
                ("path", Value::from(path)),
                ("title", Value::from(ports.helpers.translate("Import"))),
                ("component", Value::from("core/legacy")),
                ("redirect", Value::from(to)),
                ("data", empty_map()),
            ])));
        }
        Some(Importer::Screen(screen)) => screen,
        None => match resolve_legacy(ports, &lookup, base.user.0 as u64) {
            Some(legacy) => legacy,
            None => return Err(not_found(ports)),
        },
    };
    Ok(Answer::Page(legacy_page(
        ports, path, &lookup, &legacy, &base.tree,
    )))
}

/// The requested page, as `get_page()` reads it.
struct PageRequest<'a> {
    call: &'a AdminCall,
    /// As requested (`index.php` for the empty path).
    path: &'a str,
    /// With its area's prefix.
    lookup: &'a str,
    context: AdminContext,
}

/// A registered page's answer: `{path, title, component, textDomains, scriptTranslations, data, help, menuCurrent}`
/// and `module` for a component outside `core/`. The help is read (and kses'd) here, after the data callback.
fn native_page_value(
    ports: &ShellPorts,
    path: &str,
    context: AdminContext,
    native: &AdminPage,
    data: IndexMap<String, Value>,
) -> Value {
    let strings =
        |list: &[String]| Value::List(list.iter().map(|s| Value::from(s.as_str())).collect());
    let menu_current = match data.get("menuCurrent") {
        Some(Value::String(current)) if !current.is_empty() => Value::from(current.as_str()),
        // Else the registration's `menu_current`, with or without a menu placement (the reference's
        // `get_menu_current()`), else the page's own item.
        _ => native
            .menu_current
            .as_ref()
            .or_else(|| native.menu.as_ref().and_then(|menu| menu.current.as_ref()))
            .map_or(Value::Null, |current| Value::from(current.as_str())),
    };
    let component = native.component.as_str();
    let mut page = Value::map([
        ("path", Value::from(path)),
        (
            "title",
            Value::from(ports.helpers.strip_tags(&native.title)),
        ),
        ("component", Value::from(component)),
        ("textDomains", strings(&native.text_domains)),
        ("scriptTranslations", strings(&native.script_translations)),
        ("data", Value::Map(data)),
        ("help", page_help(ports, path, context)),
        ("menuCurrent", menu_current),
    ]);
    if !component.starts_with("core/")
        && let Value::Map(fields) = &mut page
    {
        fields.insert(
            "module".to_owned(),
            Value::from(native.module.as_deref().unwrap_or("")),
        );
    }
    page
}

/// A registered page, which the user may open or is refused.
fn native_page(
    ports: &ShellPorts,
    request: &PageRequest<'_>,
    native: AdminPage,
    base: &Rc<Base>,
) -> Answer {
    let user = base.user.0 as u64;
    if !ports
        .identity
        .can(Some(user), &page_capability(&native), &[])
    {
        return Answer::Reply(refused(ports, request.lookup, request.context));
    }
    let data = if matches!(native.data, PageData::None) {
        Data::Values(IndexMap::new())
    } else {
        // A data callback that exits ends the request: the client still gets the router's answer, with no data, built
        // when the exit happens, as the reference would have read it after the callback.
        let exit: DataExitAnswer = {
            let (ports, base, native) = (ports.clone(), base.clone(), native.clone());
            let (path, context) = (request.path.to_owned(), request.context);
            Rc::new(move || {
                let page = native_page_value(&ports, &path, context, &native, IndexMap::new());
                match base.answer(&ports, Some(page)) {
                    Ok(body) => (200, body),
                    Err(error) => {
                        let reply = error_reply(error);
                        (reply.status, reply.body)
                    }
                }
            })
        };
        ports.helpers.set_data_exit_answer(Some(exit));
        let data = page_data(ports, request.call, &native, user);
        ports.helpers.set_data_exit_answer(None);
        data
    };
    match data {
        // The classic screen redirects on its GET: the admin site goes there. No help is read.
        Data::Redirect(to) => Answer::Page(Value::map([
            ("path", Value::from(request.path)),
            (
                "title",
                Value::from(ports.helpers.strip_tags(&native.title)),
            ),
            ("component", Value::from(native.component.as_str())),
            ("redirect", Value::from(to)),
            ("data", empty_map()),
        ])),
        Data::Values(data) => Answer::Page(native_page_value(
            ports,
            request.path,
            request.context,
            &native,
            data,
        )),
    }
}

/// A page's data: its values, or where it redirects.
enum Data {
    Values(IndexMap<String, Value>),
    Redirect(String),
}

/// `get_page_data()`: the page's data callback's (or data route's) answer. A `WP_Admin_Page_Redirect` arrives as a
/// 303 `{redirect, location: null}`; its path is checked again, so that no unsafe path is ever sent. Anything but a
/// map, and any failure, is no data: the page is still answered (`_wp_admin_capture_value()`).
fn page_data(ports: &ShellPorts, call: &AdminCall, page: &AdminPage, user: u64) -> Data {
    let empty = || Data::Values(IndexMap::new());
    let reply = match &page.data {
        PageData::None => return empty(),
        PageData::Source(source) => source.data(call),
        PageData::Route(route) => route_data(ports, call, route, user),
    };
    let Ok(reply) = reply else {
        return empty();
    };
    if reply.status == 303 {
        return match reply.body.get("redirect") {
            Some(Value::String(to)) => safe_admin_path(to).map_or_else(empty, Data::Redirect),
            _ => empty(),
        };
    }
    match reply.body {
        Value::Map(data) if (200..300).contains(&reply.status) => Data::Values(data),
        _ => empty(),
    }
}

/// The answer of a page's data route: a plain admin route the user may call (its own capability checked as the
/// admin router checks it), called as a `GET` with the router's request. An operation's route, or one the user may
/// not call, gives no data.
fn route_data(
    ports: &ShellPorts,
    call: &AdminCall,
    route: &RouteName,
    user: u64,
) -> Result<AdminReply, AdminError> {
    let no_data = || Ok(AdminReply::ok(empty_map()));
    let Some(found) = ports.routes.routes().into_iter().find(|r| &r.name == route) else {
        return no_data();
    };
    if let Some(capability) = &found.capability
        && !ports.identity.can(Some(user), capability, &[])
    {
        return no_data();
    }
    match found.handler {
        RouteHandler::Plain(handler) => handler.handle(&AdminCall {
            route: route.clone(),
            method: speedyspec_rest_contracts::RestMethod::Get,
            ..call.clone()
        }),
        // An operation's data route needs the operation pipeline, which the router does not run.
        RouteHandler::Operation(_) => no_data(),
    }
}

/// `get_page_help()`: the help registered for the path (without its area's prefix), titles as text and content and
/// sidebar through `wp_kses_post()`.
fn page_help(ports: &ShellPorts, path: &str, context: AdminContext) -> Value {
    let path = match context {
        AdminContext::Site => path,
        AdminContext::Network | AdminContext::User => path
            .strip_prefix(context.as_str())
            .and_then(|rest| rest.strip_prefix('/'))
            .unwrap_or(path),
    };
    let (tabs, sidebar) = ports.pages.help(path, context);
    let tabs = tabs
        .into_iter()
        .map(|tab| {
            Value::map([
                ("id", Value::from(tab.id)),
                ("title", Value::from(ports.helpers.strip_tags(&tab.title))),
                (
                    "content",
                    Value::from(ports.helpers.kses_post(&tab.content)),
                ),
                ("priority", Value::Int(tab.priority)),
            ])
        })
        .collect();
    Value::map([
        ("tabs", Value::List(tabs)),
        (
            "sidebar",
            sidebar.map_or(Value::Null, |s| Value::from(ports.helpers.kses_post(&s))),
        ),
    ])
}

/// The refusal of a registered page: 403 `rest_forbidden`, with the classic screen's message as `markup` (or null).
fn refused(ports: &ShellPorts, lookup: &str, context: AdminContext) -> AdminReply {
    // `rest_authorization_required_code()`: the caller is signed in.
    let status = 403;
    AdminReply {
        status,
        body: Value::map([
            ("code", Value::from("rest_forbidden")),
            (
                "message",
                Value::from(
                    ports
                        .helpers
                        .translate("Sorry, you are not allowed to access this page."),
                ),
            ),
            (
                "data",
                Value::map([
                    ("status", Value::Int(i64::from(status))),
                    ("markup", denied_markup(ports, lookup, context)),
                ]),
            ),
        ]),
        headers: Vec::new(),
    }
}

/// `get_denied_markup()`: the message the classic screen shows a user who may not open it. The page's classic screen
/// is entered (as its GET) and `admin_page_access_denied` fired: the first `wp_die()` message wins; a redirect is
/// dropped; what callbacks print is discarded. With no message, the classic menu's own refusal when it refuses the
/// screen. Sent through `wp_kses()` with links (`href`), `code`, `strong` and `em`; null when there is none.
fn denied_markup(ports: &ShellPorts, lookup: &str, context: AdminContext) -> Value {
    let entry = ports.helpers.page_screen(lookup, context);
    let Ok(scope) = ports.classic.enter_screen(&entry, None) else {
        return Value::Null;
    };
    let mut message = match scope.do_action("admin_page_access_denied", &[]) {
        Err(Interrupted::Died { message, .. }) => Some(message),
        // A redirect (then exit) must not end the request; it is dropped.
        Ok(_) | Err(Interrupted::Redirect { .. } | Interrupted::Exited) => None,
    };
    drop(scope);
    if message.is_none() && ports.helpers.menu_refuses_screen(lookup, context) {
        message = Some(
            ports
                .helpers
                .translate("Sorry, you are not allowed to access this page."),
        );
    }
    message.map_or(Value::Null, |message| {
        let allowed: &[(&str, &[&str])] = &[
            ("a", &["href"]),
            ("code", &[]),
            ("strong", &[]),
            ("em", &[]),
        ];
        Value::from(ports.helpers.kses(&message, allowed))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn area_paths() {
        assert_eq!(
            area_path("sites.php", AdminContext::Network),
            "network/sites.php"
        );
        assert_eq!(
            area_path("network/sites.php", AdminContext::Network),
            "network/sites.php"
        );
        assert_eq!(area_path("index.php", AdminContext::Site), "index.php");
        assert_eq!(area_path("", AdminContext::User), "user/index.php");
    }
}
