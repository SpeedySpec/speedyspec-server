//! `legacySections`: what plugins add to a settings screen (the Settings API's sections and fields, and the actions the
//! screen prints inside its own markup), captured on the classic screen as the reference's
//! `wp_admin_capture_settings_sections()` captures it.
//!
//! Patterns: Ports and Adapters (the screen is `ClassicEnvironment`, the registrations `SettingsSections`, the
//! WordPress helpers `SettingsHelpers` and `ShellHelpers`); Memento (the screen scope puts back `$title`,
//! `$parent_file`, the superglobals and the screen when it drops); Value Object ([`LegacySections`]).

use indexmap::IndexMap;
use speedyspec_admin_contracts::{AdminError, CapturedAssets, ScreenEntry, ScreenScope};
use speedyspec_operation_contracts::Value;
use speedyspec_wp_settings_contracts::{SettingsSection, SettingsSections};

use crate::SettingsPorts;

/// The screen titles of the classic settings screens (`_wp_admin_enter_settings_screen()`'s table); any other page is
/// "Settings".
const TITLES: [(&str, &str); 7] = [
    ("general", "General Settings"),
    ("writing", "Writing Settings"),
    ("reading", "Reading Settings"),
    ("discussion", "Discussion Settings"),
    ("media", "Media Settings"),
    ("privacy", "Privacy"),
    ("permalink", "Permalink Settings"),
];

/// What plugins add to a settings screen (Value Object): the sections (`form-table` ones first, then the registered
/// ones), each named action's output when actions were asked for, and the assets all of it enqueued.
#[derive(Clone, Debug, PartialEq)]
pub struct LegacySections {
    pub sections: Vec<Value>,
    pub actions: Option<IndexMap<String, Value>>,
    pub assets: CapturedAssets,
}

impl LegacySections {
    /// `{sections[, actions], scripts, styles, ajaxurl}`: `actions` only when actions were asked for.
    pub fn to_value(&self) -> Value {
        let mut entries = vec![("sections", Value::List(self.sections.clone()))];
        if let Some(actions) = &self.actions {
            entries.push(("actions", Value::Map(actions.clone())));
        }
        entries.push((
            "scripts",
            Value::List(self.assets.scripts.iter().map(|a| a.to_value()).collect()),
        ));
        entries.push((
            "styles",
            Value::List(self.assets.styles.iter().map(|a| a.to_value()).collect()),
        ));
        entries.push(("ajaxurl", Value::from(self.assets.ajaxurl.as_str())));
        Value::map(entries)
    }
}

/// `wp_admin_capture_settings_sections( $page, $table_sections, $actions )`: enters the classic screen
/// `options-{page}` (with its `$title` and `$parent_file`, as a GET with no request data) and, on it, runs each
/// action, captures the fields of each table section that has some (`position: "form-table"`) and then each
/// registered section (`position: "section"`); the assets enqueued throughout are captured around it all.
///
/// - A screen that cannot be entered or made current gives no sections, and every action `error: true`; nothing more
///   runs on it. An unbound area the screen needs (`Unavailable { area }`, `screen` for no Screens) is added to the
///   unavailable areas; a `current_screen` callback's failure was logged by the screen; any other fault is logged
///   here ([`SettingsHelpers::error_log`](crate::SettingsHelpers::error_log)).
/// - A failing action or callback is `error: true` on its item, with no html; the rest is still captured. A callback
///   that `exit`s ends the request: nothing more runs (the exit answer is the response), and the screen is left.
/// - With `sections` (the `settings` area) unbound nothing is entered or run: no sections, each action unrun and
///   `hooked: false` (its hooks are read only on the screen, which is not entered), and `settings` is unavailable.
///
/// The second value is the unavailable areas.
pub fn capture_settings_sections(
    p: &SettingsPorts,
    page: &str,
    table_sections: &[&str],
    actions: &[&str],
) -> (LegacySections, Vec<&'static str>) {
    let actions = unique(actions);
    let wants_actions = !actions.is_empty();
    let Some(registered) = p.sections.as_deref() else {
        let captured = LegacySections {
            sections: Vec::new(),
            actions: wants_actions.then(|| unrun_actions(&actions, |_| false, false)),
            assets: no_assets(p),
        };
        return (captured, vec!["settings"]);
    };

    let mut unavailable = Vec::new();
    let mut sections = Vec::new();
    let mut outputs = IndexMap::new();
    let entry = settings_screen(p, page);
    let scope = match p.shell.classic.enter(&entry, None) {
        Ok(scope) => scope,
        // Not even entered: nothing ran, and no plugin code can have failed.
        Err(err) => {
            screen_fault(p, &entry, &err, false, &mut unavailable);
            let hooked = |action: &str| p.shell.helpers.has_action(action);
            let captured = LegacySections {
                sections,
                actions: wants_actions.then(|| unrun_actions(&actions, hooked, true)),
                assets: no_assets(p),
            };
            return (captured, unavailable);
        }
    };
    let assets = scope.capture_assets(&mut || {
        // Made current before the registrations are read: plugins may add their fields on current_screen.
        let entered = scope.set_screen();
        if let Err(err) = &entered {
            screen_fault(p, &entry, err, true, &mut unavailable);
        }
        let on_screen = entered.is_ok() && !scope.exited();
        for action in &actions {
            if scope.exited() {
                return;
            }
            // Read on the screen, as the classic screen reads it once the screen is current.
            let hooked = p.shell.helpers.has_action(action);
            let output = if !on_screen {
                action_output(hooked, "", true)
            } else if hooked {
                match scope.do_action(action, &[]) {
                    Ok(html) => action_output(true, &html, false),
                    // Threw, died, redirected or exited: logged by the screen, and reported here.
                    Err(_) => action_output(true, "", true),
                }
            } else {
                action_output(false, "", false)
            };
            outputs.insert((*action).to_owned(), output);
        }
        if !on_screen {
            return;
        }
        for section in unique(table_sections) {
            if scope.exited() {
                return;
            }
            let fields = capture_fields(scope.as_ref(), registered, page, section);
            if fields.is_empty() {
                continue;
            }
            sections.push(section_value(
                section,
                "form-table",
                "",
                "",
                ("", false),
                "",
                fields,
            ));
        }
        if scope.exited() {
            return;
        }
        for section in registered.sections(page) {
            if scope.exited() {
                return;
            }
            sections.push(registered_section(
                p,
                scope.as_ref(),
                registered,
                page,
                &section,
            ));
        }
    });
    // Dropping the scope restores the screen, `$title`, `$parent_file` and the superglobals.
    drop(scope);
    let captured = LegacySections {
        sections,
        actions: wants_actions.then_some(outputs),
        assets,
    };
    (captured, unavailable)
}

/// `_wp_admin_enter_settings_screen()`'s screen: `options-{page}` with its classic `$title` and `$parent_file`, and
/// the screen's own (empty) query.
fn settings_screen(p: &SettingsPorts, page: &str) -> ScreenEntry {
    let title = TITLES
        .iter()
        .find(|(slug, _)| *slug == page)
        .map_or("Settings", |(_, title)| title);
    ScreenEntry {
        screen_id: format!("options-{page}"),
        query: Default::default(),
        pagenow: None,
        hook_suffix: None,
        plugin_page: None,
        title: Some(p.shell.helpers.translate(title)),
        parent_file: Some("options-general.php".into()),
        submenu_file: None,
        typenow: None,
        page_hook: None,
    }
}

/// A registered section: its `before` (`sprintf()`'d with its escaped class when it has one) and `after`,
/// `wp_kses_post()`'d, its callback's output, and its fields.
fn registered_section(
    p: &SettingsPorts,
    scope: &dyn ScreenScope,
    registered: &dyn SettingsSections,
    page: &str,
    section: &SettingsSection,
) -> Value {
    let kses = |html: &str| {
        if html.is_empty() {
            String::new()
        } else {
            p.shell.helpers.kses_post(html)
        }
    };
    let before = if section.before_section.is_empty() || section.section_class.is_empty() {
        kses(&section.before_section)
    } else {
        let class = p.helpers.esc_attr(&section.section_class);
        kses(&p.helpers.sprintf(&section.before_section, &[&class]))
    };
    let rendered = section
        .has_callback
        .then(|| registered.render_section(page, &section.id));
    let (html, error) = rendered
        .as_ref()
        .map_or(("", false), |r| (r.html.as_str(), r.error));
    let fields = if scope.exited() {
        Vec::new()
    } else {
        capture_fields(scope, registered, page, &section.id)
    };
    section_value(
        &section.id,
        "section",
        &section.title,
        &before,
        (html, error),
        &kses(&section.after_section),
        fields,
    )
}

/// `_wp_admin_capture_settings_fields( $page, $section )`: each field's callback output, `error: true` (no html) for
/// one that failed. Stops once a callback exits.
fn capture_fields(
    scope: &dyn ScreenScope,
    registered: &dyn SettingsSections,
    page: &str,
    section: &str,
) -> Vec<Value> {
    let mut fields = Vec::new();
    for field in registered.fields(page, section) {
        if scope.exited() {
            break;
        }
        let rendered = registered.render_field(page, section, &field.id);
        let html = if rendered.error { "" } else { &rendered.html };
        fields.push(Value::map([
            ("id", Value::from(field.id.as_str())),
            ("title", Value::from(field.title.as_str())),
            ("html", Value::from(html)),
            ("labelFor", Value::from(field.label_for.as_str())),
            ("class", Value::from(field.class.as_str())),
            ("error", Value::Bool(rendered.error)),
        ]));
    }
    fields
}

/// `{id, position, title, before, html, after, error, fields}`.
fn section_value(
    id: &str,
    position: &str,
    title: &str,
    before: &str,
    (html, error): (&str, bool),
    after: &str,
    fields: Vec<Value>,
) -> Value {
    let html = if error { "" } else { html };
    Value::map([
        ("id", Value::from(id)),
        ("position", Value::from(position)),
        ("title", Value::from(title)),
        ("before", Value::from(before)),
        ("html", Value::from(html)),
        ("after", Value::from(after)),
        ("error", Value::Bool(error)),
        ("fields", Value::List(fields)),
    ])
}

/// `{hooked, html, error}`.
fn action_output(hooked: bool, html: &str, error: bool) -> Value {
    Value::map([
        ("hooked", Value::Bool(hooked)),
        ("html", Value::from(html)),
        ("error", Value::Bool(error)),
    ])
}

/// The areas the admin API names as unavailable, as `&'static str` (the answer's `unavailable` list).
const AREAS: [&str; 12] = [
    "screen", "settings", "taxonomy", "posts", "media", "avatars", "i18n", "sites", "privacy",
    "users", "scripts", "styles",
];

/// Why the settings screen could not be entered (`set_screen`: made current), answered deliberately:
/// - `Unavailable { area }`: the area is unavailable;
/// - `ss_admin_screen_failed` from `set_screen`: a `current_screen` callback failed, which the screen logged;
/// - anything else (an infrastructure fault, or an area the admin API does not name): logged here.
fn screen_fault(
    p: &SettingsPorts,
    entry: &ScreenEntry,
    err: &AdminError,
    made_current: bool,
    unavailable: &mut Vec<&'static str>,
) {
    match err {
        AdminError::Unavailable { area } => {
            if let Some(area) = AREAS.iter().find(|known| **known == area.as_str()) {
                unavailable.push(area);
                return;
            }
        }
        AdminError::Handler { code, .. } if made_current && code == "ss_admin_screen_failed" => {
            return;
        }
        _ => {}
    }
    let step = if made_current { "making" } else { "entering" };
    p.helpers.error_log(&format!(
        "speedyspec admin settings: {step} the settings screen {} failed: {err}",
        entry.screen_id
    ));
}

/// The actions of a capture that runs none: each `{hooked, html: "", error}`.
fn unrun_actions(
    actions: &[&str],
    hooked: impl Fn(&str) -> bool,
    error: bool,
) -> IndexMap<String, Value> {
    actions
        .iter()
        .map(|action| {
            (
                (*action).to_owned(),
                action_output(hooked(action), "", error),
            )
        })
        .collect()
}

/// What a capture that entered no screen reports: nothing enqueued, and the classic `ajaxurl`.
fn no_assets(p: &SettingsPorts) -> CapturedAssets {
    CapturedAssets {
        scripts: Vec::new(),
        styles: Vec::new(),
        ajaxurl: p.shell.helpers.ajax_url(),
    }
}

/// `array_unique()`: the first of each, in order.
fn unique<'a>(names: &[&'a str]) -> Vec<&'a str> {
    let mut seen = Vec::with_capacity(names.len());
    for name in names {
        if !seen.contains(name) {
            seen.push(*name);
        }
    }
    seen
}
