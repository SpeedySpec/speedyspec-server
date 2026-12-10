//! `GET dashboard`: `wp_admin_get_dashboard( $context, $query )` ([`get_dashboard`]). The classic menu is loaded, the
//! classic Dashboard screen entered, `wp_dashboard_setup()` run and the plugin widgets captured inside it (through
//! `DashboardSetup`), then each part of the answer is built in the screen, each on its own: a part that fails takes
//! the reference's fallback ([`capture_value`]), and a core widget that fails is answered as a plugin widget that
//! failed. The screen is left, then `$wp_meta_boxes` and `$wp_dashboard_control_callbacks` are restored.
//!
//! Patterns: Transaction Script ([`get_dashboard`]); Memento (`DashboardSetup::preserve`, dropped after the screen
//! scope); Value Object ([`DashboardAnswer`]); Strategy ([`crate::widgets::widget_data`], per core widget).

use std::collections::BTreeMap;

use speedyspec_admin::text::sprintf;
use speedyspec_admin_content::errors::{checked, failed, internal};
use speedyspec_admin_content::{ContentPorts, php_int, php_string};
use speedyspec_admin_contracts::{
    AdminCall, AdminContext, AdminError, CapturedAssets, ScreenEntry,
};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::{CapturedBox, DashboardError, DashboardSetup};

use crate::core_ids::core_ids;
use crate::help::help;
use crate::screen_options::screen_options;
use crate::welcome::{remind_later, welcome};
use crate::widgets::{WidgetEnv, WidgetOutcome, widget_data};

/// The area named when no `DashboardSetup` is bound.
const AREA: &str = "dashboard";

/// The contexts the classic Dashboard prints its containers in (`wp_dashboard()`).
const CONTAINERS: [&str; 4] = ["normal", "side", "column3", "column4"];

/// The Dashboard's data, in the reference's key order (`unavailable` last, only when an area is missing).
#[derive(Clone, Debug, PartialEq)]
pub struct DashboardAnswer {
    pub context: AdminContext,
    pub screen: String,
    /// `layout.contexts`: each context with its box ids, in the classic order ([`order_contexts`]).
    pub contexts: Vec<(String, Vec<String>)>,
    /// Each box id with its box.
    pub boxes: Vec<(String, Value)>,
    pub reordering: bool,
    pub columns: i64,
    /// `{value, label}` each.
    pub column_choices: Vec<Value>,
    pub screen_options: Value,
    /// Each core widget id with its data.
    pub widgets: Vec<(String, Value)>,
    /// Each other box id with `{html, error, configurable}`.
    pub plugin_widgets: Vec<(String, Value)>,
    pub assets: Value,
    pub welcome: Value,
    pub help: Vec<(String, Value)>,
    pub remind_later: Value,
    /// The areas a part needed and found unbound, in the order they were met.
    pub unavailable: Vec<String>,
}

impl DashboardAnswer {
    /// The reference's default `$data`: no boxes, no widgets, reordering on, no columns, `assets` as
    /// `wp_admin_capture_assets( '__return_null' )` answers.
    pub fn defaults(context: AdminContext, screen: &str, assets: Value) -> Self {
        DashboardAnswer {
            context,
            screen: screen.to_owned(),
            contexts: Vec::new(),
            boxes: Vec::new(),
            reordering: true,
            columns: 0,
            column_choices: Vec::new(),
            screen_options: Value::Null,
            widgets: Vec::new(),
            plugin_widgets: Vec::new(),
            assets,
            welcome: Value::Null,
            help: Vec::new(),
            remind_later: Value::Null,
            unavailable: Vec::new(),
        }
    }

    /// Lists `area` under `unavailable`, once.
    pub fn add_unavailable(&mut self, area: &str) {
        if !self.unavailable.iter().any(|a| a == area) {
            self.unavailable.push(area.to_owned());
        }
    }

    /// The answer: `layout.contexts`, `boxes`, `widgets`, `pluginWidgets` and `help` are objects even when empty.
    pub fn to_value(&self) -> Value {
        let contexts = Value::map(self.contexts.iter().map(|(context, ids)| {
            (
                context.clone(),
                Value::List(ids.iter().map(|id| Value::from(id.as_str())).collect()),
            )
        }));
        let mut entries = vec![
            ("context", Value::from(self.context.as_str())),
            ("screen", Value::from(self.screen.as_str())),
            ("layout", Value::map([("contexts", contexts)])),
            ("boxes", Value::map(self.boxes.clone())),
            ("reordering", Value::Bool(self.reordering)),
            ("columns", Value::Int(self.columns)),
            ("columnChoices", Value::List(self.column_choices.clone())),
            ("screenOptions", self.screen_options.clone()),
            ("widgets", Value::map(self.widgets.clone())),
            ("pluginWidgets", Value::map(self.plugin_widgets.clone())),
            ("assets", self.assets.clone()),
            ("welcome", self.welcome.clone()),
            ("help", Value::map(self.help.clone())),
            ("remindLater", self.remind_later.clone()),
        ];
        if !self.unavailable.is_empty() {
            entries.push((
                "unavailable",
                Value::List(
                    self.unavailable
                        .iter()
                        .map(|a| Value::from(a.as_str()))
                        .collect(),
                ),
            ));
        }
        Value::map(entries)
    }
}

/// The screen id of a context's Dashboard: `dashboard`, `dashboard-network` or `dashboard-user`.
pub fn screen_id(context: AdminContext) -> String {
    match context {
        AdminContext::Site => "dashboard".to_owned(),
        other => format!("dashboard-{}", other.as_str()),
    }
}

/// `wp_parse_url( $path, PHP_URL_QUERY )`: what follows the first `?`, up to a `#` (a `#` before any `?` leaves no
/// query); `""` without one.
pub fn path_query(path: &str) -> &str {
    let before_fragment = path.split_once('#').map_or(path, |(before, _)| before);
    before_fragment.split_once('?').map_or("", |(_, q)| q)
}

/// The query the classic screen is entered with: `$query` as `wp_parse_str()` gave it, without `edit`
/// (`unset( $query['edit'] )`: the "Configure" form stays on the classic screen). `ScreenEntry`'s query holds strings,
/// so a nested value is kept under its bracketed key (`n[0]`, `welcome[x]`), which the screen's `$_GET` nests again.
pub fn screen_query(query: &Value) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (key, value) in entries(query) {
        if key != "edit" {
            flatten(&key, &value, &mut out);
        }
    }
    out
}

/// A PHP array's entries, a list's keyed by position.
fn entries(value: &Value) -> Vec<(String, Value)> {
    match value {
        Value::Map(map) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        Value::List(items) => items
            .iter()
            .enumerate()
            .map(|(i, v)| (i.to_string(), v.clone()))
            .collect(),
        _ => Vec::new(),
    }
}

fn flatten(key: &str, value: &Value, out: &mut BTreeMap<String, String>) {
    match value {
        Value::Map(_) | Value::List(_) => {
            for (sub, inner) in entries(value) {
                flatten(&format!("{key}[{sub}]"), &inner, out);
            }
        }
        scalar => {
            out.insert(key.to_owned(), php_string(scalar));
        }
    }
}

/// `$query[ $key ]` read as the route reads it: `None` when it is not set, else `! empty( $query[ $key ] )` (a
/// non-empty array is set and truthy, `welcome[x]=0` included; `""` and `"0"` are not).
pub fn query_flag(query: &Value, key: &str) -> Option<bool> {
    let value = query.get(key)?;
    Some(match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::String(s) => !(s.is_empty() || s == "0"),
        Value::Binary(b) => !(b.is_empty() || b.as_slice() == b"0"),
        Value::List(items) => !items.is_empty(),
        Value::Map(map) => !map.is_empty(),
        Value::DateTime(_) => true,
    })
}

/// `_wp_admin_dashboard_order_contexts( $contexts )`: `normal`, `side`, `column3` and `column4` first, the other
/// contexts after them in their order.
pub fn order_contexts(contexts: Vec<(String, Vec<String>)>) -> Vec<(String, Vec<String>)> {
    let mut ordered: Vec<(String, Vec<String>)> = Vec::with_capacity(contexts.len());
    for container in CONTAINERS {
        if let Some((name, ids)) = contexts.iter().find(|(name, _)| name == container) {
            ordered.push((name.clone(), ids.clone()));
        }
    }
    for (name, ids) in contexts {
        if !ordered.iter().any(|(n, _)| *n == name) {
            ordered.push((name, ids));
        }
    }
    ordered
}

/// `_wp_admin_capture_value( $callback, $fallback, $label )` for a part built through the ports: the part's value,
/// or `fallback` when it failed (a `DashboardError`, or a helper that died or threw while it ran, whose partly built
/// value is discarded). What the part printed is discarded by the adapters; the failure is logged by the adapter that
/// met it.
pub fn capture_value<T, E>(
    p: &ContentPorts,
    fallback: T,
    part: impl FnOnce() -> Result<T, E>,
) -> T {
    let built = part();
    let helper_failed = p.helpers.take_failure().is_some();
    match built {
        Ok(value) if !helper_failed => value,
        _ => fallback,
    }
}

/// A part of the Dashboard that failed (a port, a hook or a helper): [`capture_value`] answers the part's fallback; it
/// never reaches the response.
pub(crate) fn part_failed() -> AdminError {
    AdminError::Handler {
        code: "ss_admin_part_failed".to_owned(),
        message: String::new(),
        status: 500,
    }
}

/// What the core widgets and the captured boxes come to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WidgetEntries {
    /// Each core widget's data.
    pub widgets: Vec<(String, Value)>,
    /// The failed core widgets, then each captured box, as `{html, error, configurable}`.
    pub plugin_widgets: Vec<(String, Value)>,
    /// The areas a core widget found unbound.
    pub unavailable: Vec<&'static str>,
}

/// `{html, error, configurable}`.
fn plugin_widget(html: &str, error: bool, configurable: bool) -> Value {
    Value::map([
        ("html", Value::from(html)),
        ("error", Value::Bool(error)),
        ("configurable", Value::Bool(configurable)),
    ])
}

/// The reference's widget loop: each core id's data (`data`, in the screen), a failed one answered as a plugin
/// widget that failed (`{html: "", error: true, configurable: false}`), and an unbound area listed too (R5), as are
/// the areas a widget answered without; then
/// each captured box, after the failed core ids (a box id already there keeps its place, as a PHP array key does).
pub fn collect_widgets(
    core: &[String],
    captured: &[CapturedBox],
    mut data: impl FnMut(&str) -> WidgetOutcome,
) -> WidgetEntries {
    let mut entries = WidgetEntries::default();
    for id in core {
        match data(id) {
            WidgetOutcome::Data(value) => entries.widgets.push((id.clone(), value)),
            WidgetOutcome::Partial(value, areas) => {
                entries.widgets.push((id.clone(), value));
                for area in areas {
                    if !entries.unavailable.contains(&area) {
                        entries.unavailable.push(area);
                    }
                }
            }
            WidgetOutcome::Failed => entries
                .plugin_widgets
                .push((id.clone(), plugin_widget("", true, false))),
            WidgetOutcome::Unavailable(area) => {
                entries
                    .plugin_widgets
                    .push((id.clone(), plugin_widget("", true, false)));
                if !entries.unavailable.contains(&area) {
                    entries.unavailable.push(area);
                }
            }
        }
    }
    for captured in captured {
        entries.plugin_widgets.push((
            captured.id.clone(),
            plugin_widget(&captured.html, captured.error, captured.configurable),
        ));
    }
    entries
}

/// `_wp_admin_dashboard_columns( $screen )`: the Layout option, when the screen has one (`screen_layout_columns`
/// inside `DashboardSetup::layout_columns`): the user's `screen_layout_{screen}` (or the default when it is 0) and a
/// choice for each count up to the most columns, labelled "1 column", "2 columns", ...; `(0, [])` without one.
fn columns(
    p: &ContentPorts,
    dashboard: &dyn DashboardSetup,
    screen: &str,
) -> Result<(i64, Vec<Value>), DashboardError> {
    let Some(layout) = dashboard.layout_columns()? else {
        return Ok((0, Vec::new()));
    };
    let mut value = php_int(
        &p.helpers
            .get_user_option(&format!("screen_layout_{screen}")),
    );
    if value == 0 && layout.default != 0 {
        value = i64::from(layout.default);
    }
    let choices = (1..=u64::from(layout.max))
        .map(|i| {
            let label = sprintf(
                &p.helpers.translate_plural("%s column", "%s columns", i),
                &[&p.helpers.number_format_i18n(i)],
            );
            Value::map([
                ("value", Value::Int(i64::try_from(i).unwrap_or(i64::MAX))),
                ("label", Value::from(label)),
            ])
        })
        .collect();
    Ok((value, choices))
}

/// `{scripts, styles, ajaxurl}`, as `wp_admin_capture_assets()` answers.
fn assets_value(assets: &CapturedAssets) -> Value {
    Value::map([
        (
            "scripts",
            Value::List(assets.scripts.iter().map(|a| a.to_value()).collect()),
        ),
        (
            "styles",
            Value::List(assets.styles.iter().map(|a| a.to_value()).collect()),
        ),
        ("ajaxurl", Value::from(assets.ajaxurl.as_str())),
    ])
}

/// `wp_admin_get_dashboard( $context, $query )`, after `check_dashboard()`, for the signed-in `call.user`; `query` is
/// the path's query as `wp_parse_str()` gave it (`ContentHelpers::wp_parse_str`).
///
/// `DashboardSetup` unbound (D2): the default data and `"unavailable": ["dashboard"]`, without loading the menu or
/// entering the screen. A screen whose `current_screen` callback failed: the default data. No screen port: the
/// default data and `"unavailable": ["screen"]`. A failure loading the classic menu ends the request as the
/// reference's exception does. Plugin failures inside the screen never fail the request.
pub fn get_dashboard(
    p: &ContentPorts,
    call: &AdminCall,
    context: AdminContext,
    query: &Value,
) -> Result<Value, AdminError> {
    let screen = screen_id(context);
    let assets = assets_value(&CapturedAssets {
        scripts: Vec::new(),
        styles: Vec::new(),
        ajaxurl: p.helpers.ajax_url(),
    });
    // The defaults' `admin_url()` runs before anything else; a filter of it that fails ends the request.
    let mut data = checked(p, Ok(DashboardAnswer::defaults(context, &screen, assets)))?;

    let Some(dashboard) = p.dashboard.clone() else {
        data.add_unavailable(AREA);
        return Ok(data.to_value());
    };

    p.helpers
        .load_classic_menu(context)
        .map_err(|failure| failed(p, failure))?;

    // Declared before the scope, so it is dropped after it: the screen is left first, then the boxes restored.
    let _memento = dashboard.preserve();
    let entry = ScreenEntry {
        screen_id: screen.clone(),
        query: screen_query(query),
        pagenow: Some("index.php".to_owned()),
        hook_suffix: Some("index.php".to_owned()),
        plugin_page: None,
        title: None,
        parent_file: None,
        submenu_file: None,
        typenow: None,
        page_hook: None,
    };
    let scope = match p.classic.enter_screen(&entry, None) {
        Ok(scope) => scope,
        // A current_screen callback failed: there is no screen to set up.
        Err(AdminError::Handler { code, .. }) if code == "ss_admin_screen_failed" => {
            return Ok(data.to_value());
        }
        Err(AdminError::Unavailable { area }) => {
            data.add_unavailable(&area);
            return Ok(data.to_value());
        }
        // `enter_screen()` answers only the two above.
        Err(_) => return Err(internal(p)),
    };

    let mut core: Vec<String> = Vec::new();
    let mut captured: Vec<CapturedBox> = Vec::new();
    let assets = scope.capture_assets(&mut || {
        // `_wp_admin_dashboard_set_up()`: the setup's failure is logged by the adapter; the boxes it registered
        // before failing are kept.
        let _ = dashboard.set_up(context);
        // Boxes that cannot be read are none: every box the capture then finds is a plugin's.
        core = dashboard
            .contexts(&screen)
            .map(|contexts| core_ids(&contexts))
            .unwrap_or_default();
        captured = dashboard.capture_boxes(&screen, &core);
        // The Site Health widget's style and script: the detached admin renders it from data.
        dashboard.dequeue_site_health();
    });
    data.assets = assets_value(&assets);

    if let Some(layout) = capture_value(p, None, || dashboard.layout(&screen).map(Some)) {
        data.contexts = order_contexts(layout.contexts);
        data.boxes = layout.boxes;
    }

    // Signed in: `check_dashboard()` answered 401 otherwise.
    let user = call.user.unwrap_or_default();
    let env = WidgetEnv {
        call,
        scope: scope.as_ref(),
        user,
        context,
    };
    let entries = collect_widgets(&core, &captured, |id| {
        let outcome = widget_data(p, &env, id);
        // A helper that failed inside the widget's data: `_wp_admin_capture_value()` answered `null`.
        if p.helpers.take_failure().is_some() {
            WidgetOutcome::Failed
        } else {
            outcome
        }
    });
    data.widgets = entries.widgets;
    data.plugin_widgets = entries.plugin_widgets;
    for area in entries.unavailable {
        data.add_unavailable(area);
    }

    let (columns, choices) = capture_value(p, (0, Vec::new()), || {
        columns(p, dashboard.as_ref(), &screen)
    });
    data.reordering = capture_value(p, true, || dashboard.reordering_enabled());
    data.columns = columns;
    data.column_choices = choices.clone();

    if context != AdminContext::Network {
        data.welcome = capture_value(p, None, || {
            welcome(p, dashboard.as_ref(), scope.as_ref(), user, &screen, query)
        })
        .unwrap_or(Value::Null);
        data.remind_later =
            capture_value(p, None, || remind_later(p, query)).unwrap_or(Value::Null);
    }

    // After the Welcome panel: a `welcome` argument changes what the checkbox shows.
    let layout_option = Value::map([
        ("value", Value::Int(columns)),
        ("choices", Value::List(choices)),
    ]);
    data.screen_options = capture_value(p, None, || {
        screen_options(p, dashboard.as_ref(), user, &screen, &layout_option)
    })
    .unwrap_or(Value::Null);
    data.help = match capture_value(p, Value::Null, || {
        help(p, dashboard.as_ref(), user, context)
    }) {
        Value::Map(map) => map.into_iter().collect(),
        _ => Vec::new(),
    };

    drop(scope);
    Ok(data.to_value())
}
