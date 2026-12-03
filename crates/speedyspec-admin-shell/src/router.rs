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
//! The manifest adds `features: []` (Ruling R15): the journal and live updates arrive in later phases.
//!
//! Patterns: Ports and Adapters (every read goes through [`ShellPorts`]); Composite (the menu tree, built by
//! [`MenuBuilder`]).

use indexmap::IndexMap;
use speedyspec_admin::{MenuBuilder, safe_admin_path};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, AdminPage, AdminReply, Interrupted, MenuTree, PageData,
    PlainRouteHandler, RouteHandler, RouteName, with_unavailable,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_users_contracts::UserId;

use crate::errors::{checked, error, internal, invalid_params, not_logged_in};
use crate::importer::{Importer, importer_screen};
use crate::imports::imports;
use crate::legacy::{empty_map, legacy_page, resolve_legacy};
use crate::page_lookup::{find_help, find_page};
use crate::router_version::{fingerprint, refresh_router_version, router_version};
use crate::session::{caller, param};
use crate::value::{hook_int, hook_value};
use crate::{PortsFactory, ShellPorts};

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
struct Args {
    /// `None`: no `path` was given, so the answer has no page.
    path: Option<String>,
    context: AdminContext,
}

/// The route's arguments, as `WP_REST_Request::has_valid_params()` checks them: `path` (string) and `context`
/// (`site`, `network` or `user`; default `site`). A refused request's answer is the error.
fn check_args(ports: &ShellPorts, call: &AdminCall) -> Result<Args, AdminReply> {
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

/// `get_item()`.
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
    refresh_router_version(
        ports,
        &fingerprint(&pages, &replacements, &slots),
        AdminContext::Site,
    )?;
    let mut unavailable = Vec::new();
    let mut manifest = manifest(
        ports,
        user,
        &pages,
        &tree,
        replacements,
        slots,
        &mut unavailable,
    )?;
    if let Some(path) = args.path {
        let envelope = Envelope {
            manifest: &manifest,
            unavailable: &unavailable,
        };
        match page(ports, call, &path, args.context, user, &tree, envelope)? {
            Answer::Page(page) => {
                if let Value::Map(fields) = &mut manifest {
                    fields.insert("page".to_owned(), page);
                }
            }
            Answer::Reply(reply) => return Ok(reply),
        }
    }
    Ok(AdminReply::ok(finish(manifest, &unavailable)))
}

/// `body` with the areas that were not available, when any.
fn finish(body: Value, unavailable: &[&str]) -> Value {
    if unavailable.is_empty() {
        body
    } else {
        with_unavailable(body, unavailable)
    }
}

/// The manifest without its page: `apiVersion`, `version`, `locale`, `user`, `homeUrl`, `importMap`, `menu`,
/// `replacements`, `slots` and `features`.
fn manifest(
    ports: &ShellPorts,
    user: UserId,
    pages: &[AdminPage],
    tree: &MenuTree,
    replacements: Value,
    slots: Value,
    unavailable: &mut Vec<&'static str>,
) -> Result<Value, AdminError> {
    let version = router_version(ports)?;
    let (code, name, avatar) = match &ports.users {
        Some(users) => (
            users.user_locale(user).map_err(|_| internal(ports))?,
            users
                .display_name(user)
                .map_err(|_| internal(ports))?
                .unwrap_or_default(),
            users.avatar_url(user).map_err(|_| internal(ports))?,
        ),
        None => {
            unavailable.push("users");
            (String::new(), String::new(), String::new())
        }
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
    let imports =
        imports(ports, user.0 as u64, pages, &replacements, &slots).unwrap_or_else(|| {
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
        ("homeUrl", Value::from(ports.helpers.home_url("/"))),
        ("importMap", Value::map([("imports", imports)])),
        ("menu", tree.to_value()),
        ("replacements", replacements),
        ("slots", slots),
        ("features", Value::List(Vec::new())),
    ]))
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

/// The manifest so far, for the answer of a data callback that exits.
#[derive(Clone, Copy)]
struct Envelope<'a> {
    manifest: &'a Value,
    unavailable: &'a [&'static str],
}

impl Envelope<'_> {
    /// The whole answer with `page`.
    fn with_page(self, page: &Value) -> Value {
        let mut body = self.manifest.clone();
        if let Value::Map(fields) = &mut body {
            fields.insert("page".to_owned(), page.clone());
        }
        finish(body, self.unavailable)
    }
}

/// `rest_admin_page_not_found`, 404.
fn not_found(ports: &ShellPorts) -> AdminError {
    error(
        "rest_admin_page_not_found",
        ports.helpers.translate("The admin page does not exist."),
        404,
    )
}

/// `_wp_admin_area_exists()`: the network and user admins exist only on multisite.
fn area_exists(ports: &ShellPorts, context: AdminContext) -> bool {
    context == AdminContext::Site || ports.multisite
}

/// `_wp_admin_area_path()`: the path relative to `wp-admin/`, with its area's prefix.
fn area_path(path: &str, context: AdminContext) -> String {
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
    user: UserId,
    tree: &MenuTree,
    envelope: Envelope<'_>,
) -> Result<Answer, AdminError> {
    let path = if path.is_empty() { "index.php" } else { path };
    if !area_exists(ports, context) {
        return Err(not_found(ports));
    }
    let lookup = area_path(path, context);
    if let Some(native) = find_page(ports.pages.as_ref(), &lookup) {
        return native_page(ports, call, path, &lookup, context, user, &native, envelope);
    }
    let importer = match context {
        AdminContext::Site => importer_screen(ports, &lookup),
        _ => None,
    };
    let legacy = match importer {
        Some(Importer::Refused(reply)) => return Ok(Answer::Reply(reply)),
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
        None => match resolve_legacy(ports, &lookup, user.0 as u64) {
            Some(legacy) => legacy,
            None => return Err(not_found(ports)),
        },
    };
    Ok(Answer::Page(legacy_page(
        ports, path, &lookup, &legacy, tree,
    )))
}

/// A registered page, which the user may open or is refused.
#[allow(clippy::too_many_arguments)]
fn native_page(
    ports: &ShellPorts,
    call: &AdminCall,
    path: &str,
    lookup: &str,
    context: AdminContext,
    user: UserId,
    native: &AdminPage,
    envelope: Envelope<'_>,
) -> Result<Answer, AdminError> {
    if !ports
        .identity
        .can(Some(user.0 as u64), &page_capability(native), &[])
    {
        return Ok(Answer::Reply(refused(ports, lookup, context)));
    }
    let title = ports.helpers.strip_tags(&native.title);
    let component = native.component.as_str();
    let strings =
        |list: &[String]| Value::List(list.iter().map(|s| Value::from(s.as_str())).collect());
    let registered_current = native
        .menu
        .as_ref()
        .and_then(|menu| menu.current.as_ref())
        .map_or(Value::Null, |current| Value::from(current.as_str()));
    let mut page = Value::map([
        ("path", Value::from(path)),
        ("title", Value::from(title.as_str())),
        ("component", Value::from(component)),
        ("textDomains", strings(&native.text_domains)),
        ("scriptTranslations", strings(&native.script_translations)),
        ("data", empty_map()),
        ("help", page_help(ports, path, context)),
        ("menuCurrent", registered_current),
    ]);
    if !component.starts_with("core/")
        && let Value::Map(fields) = &mut page
    {
        fields.insert(
            "module".to_owned(),
            Value::from(native.module.as_deref().unwrap_or("")),
        );
    }
    // A data callback that exits ends the request: the client still gets the router's answer, with no data.
    ports
        .helpers
        .set_data_exit_answer(Some((200, envelope.with_page(&page))));
    let data = page_data(ports, call, native);
    ports.helpers.set_data_exit_answer(None);
    match data? {
        // The classic screen redirects on its GET: the admin site goes there.
        Data::Redirect(to) => Ok(Answer::Page(Value::map([
            ("path", Value::from(path)),
            ("title", Value::from(title)),
            ("component", Value::from(component)),
            ("redirect", Value::from(to)),
            ("data", empty_map()),
        ]))),
        Data::Values(data) => {
            if let Value::Map(fields) = &mut page {
                if let Some(Value::String(current)) = data.get("menuCurrent")
                    && !current.is_empty()
                {
                    fields.insert("menuCurrent".to_owned(), Value::from(current.as_str()));
                }
                fields.insert("data".to_owned(), Value::Map(data));
            }
            Ok(Answer::Page(page))
        }
    }
}

/// A page's data: its values, or where it redirects.
enum Data {
    Values(IndexMap<String, Value>),
    Redirect(String),
}

/// `get_page_data()`: the page's data callback's (or data route's) answer. A `WP_Admin_Page_Redirect` arrives as a
/// 303 `{redirect, location: null}`; its path is checked again, so that no unsafe path is ever sent. Anything but a
/// map is no data.
fn page_data(ports: &ShellPorts, call: &AdminCall, page: &AdminPage) -> Result<Data, AdminError> {
    let reply = match &page.data {
        PageData::None => return Ok(Data::Values(IndexMap::new())),
        PageData::Source(source) => source.data(call)?,
        PageData::Route(route) => route_data(ports, call, route)?,
    };
    if reply.status == 303 {
        return Ok(match reply.body.get("redirect") {
            Some(Value::String(to)) => match safe_admin_path(to) {
                Some(to) => Data::Redirect(to),
                None => Data::Values(IndexMap::new()),
            },
            _ => Data::Values(IndexMap::new()),
        });
    }
    Ok(match reply.body {
        Value::Map(data) if (200..300).contains(&reply.status) => Data::Values(data),
        _ => Data::Values(IndexMap::new()),
    })
}

/// The answer of a page's data route: a plain admin route, called as a `GET` with the router's request.
fn route_data(
    ports: &ShellPorts,
    call: &AdminCall,
    route: &RouteName,
) -> Result<AdminReply, AdminError> {
    let found = ports.routes.routes().into_iter().find(|r| &r.name == route);
    match found.map(|r| r.handler) {
        Some(RouteHandler::Plain(handler)) => handler.handle(&AdminCall {
            route: route.clone(),
            method: speedyspec_rest_contracts::RestMethod::Get,
            ..call.clone()
        }),
        // An operation's data route needs the operation pipeline, which the router does not run.
        _ => Err(internal(ports)),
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
    let (tabs, sidebar) = find_help(ports.pages.as_ref(), path, context);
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
    }
}
