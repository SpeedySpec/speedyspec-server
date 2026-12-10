//! The WordPress Events of the Events and News widget: `wp_admin_get_dashboard_events()` ([`dashboard_events`]) and
//! `_wp_admin_dashboard_events_view()` ([`events_view`], [`EventsView`]).
//!
//! `WP_Community_Events` (its HTTP request, its cache and the client's address) is the `CommunityEvents` contract;
//! the saved location is read with `get_user_option()` and written with the metadata API, as the reference does.
//!
//! Patterns: Transaction Script ([`dashboard_events`]); Value Object ([`EventsView`]).

use speedyspec_admin_content::errors::{checked, internal, port_failed, require};
use speedyspec_admin_content::{ContentPorts, php_string, php_value};
use speedyspec_admin_contracts::AdminError;
use speedyspec_admin_shell::truthy;
use speedyspec_operation_contracts::Value;
use speedyspec_wp_dashboard_contracts::CommunityEvents;
use speedyspec_wp_hooks_contracts::HookValue;
use speedyspec_wp_meta_contracts::{MetaKey, MetaType, ObjectId};

use crate::event_dates::{field, format_events};

/// The user option (and user meta) the saved location is kept in.
const SAVED_LOCATION: &str = "community-events-location";

/// The area the events need.
pub const AREA: &str = "community-events";

/// What the Events part of the widget shows (`_wp_admin_dashboard_events_view()`'s answer).
#[derive(Clone, Debug, PartialEq)]
pub struct EventsView {
    /// `app` (on load) or `user` (a search).
    pub initiated_by: &'static str,
    /// The location's description (a city), when it has one.
    pub location: Option<String>,
    /// `near-you`, `near-city`, `enter-city`, or none.
    pub message: Option<&'static str>,
    /// `list`, `none`, or none (no results shown).
    pub results: Option<&'static str>,
    /// The events, as [`format_events`] lists them.
    pub events: Vec<Value>,
    /// Whether "Want more events?" follows the list.
    pub more_events: bool,
    /// The searched city that could not be located.
    pub unknown_city: Option<String>,
    /// Whether "An error occurred." shows.
    pub error: bool,
    /// Whether the location form is open.
    pub form_open: bool,
}

impl EventsView {
    /// The view as the route answers it, in the reference's key order: `initiatedBy, location, message, results,
    /// events, moreEvents, unknownCity, error, formOpen`.
    pub fn to_value(&self) -> Value {
        let text = |t: Option<&str>| t.map_or(Value::Null, Value::from);
        Value::map([
            ("initiatedBy", Value::from(self.initiated_by)),
            ("location", text(self.location.as_deref())),
            ("message", text(self.message)),
            ("results", text(self.results)),
            ("events", Value::List(self.events.clone())),
            ("moreEvents", Value::Bool(self.more_events)),
            ("unknownCity", text(self.unknown_city.as_deref())),
            ("error", Value::Bool(self.error)),
            ("formOpen", Value::Bool(self.form_open)),
        ])
    }
}

/// PHP's `! empty( $value[ $key ] )`.
fn filled(value: &Value, key: &str) -> bool {
    field(value, key).is_some_and(truthy)
}

/// `$response[ $key ]` when it is an array (a map or a list), else an empty one, as the view reads `location`.
fn array_at(value: &Value, key: &str) -> Value {
    match field(value, key) {
        Some(found @ (Value::Map(_) | Value::List(_))) => found.clone(),
        _ => Value::map(Vec::<(&str, Value)>::new()),
    }
}

/// `$response['events']` when it is an array, else none.
pub fn response_events(response: &Value) -> Vec<Value> {
    match field(response, "events") {
        Some(Value::List(events)) => events.clone(),
        Some(Value::Map(events)) => events.values().cloned().collect(),
        _ => Vec::new(),
    }
}

/// `_wp_admin_dashboard_events_view( $response, $initiated_by, $timezone )`, the response's events already formatted
/// (`events`, [`format_events`]): what dashboard.js's `renderEventsTemplate()` decides.
pub fn events_view(response: &Value, initiated_by: &'static str, events: Vec<Value>) -> EventsView {
    let location = array_at(response, "location");
    let mut view = EventsView {
        initiated_by,
        location: None,
        message: None,
        results: None,
        events: Vec::new(),
        more_events: false,
        unknown_city: None,
        error: false,
        form_open: true,
    };

    if filled(&location, "ip") || filled(&location, "description") {
        view.message = Some(if filled(&location, "ip") {
            "near-you"
        } else {
            "near-city"
        });
        view.location = filled(&location, "description")
            .then(|| field(&location, "description").map(php_string))
            .flatten();
        view.results = Some(if events.is_empty() { "none" } else { "list" });
        view.more_events = !events.is_empty() && events.len() <= 2;
        view.events = events;
    } else if filled(response, "unknownCity") {
        view.unknown_city = field(response, "unknownCity").map(php_string);
    } else if filled(response, "error") && initiated_by == "user" {
        view.error = true;
    } else {
        view.message = Some("enter-city");
    }

    // The form closes once there is a location.
    if filled(&location, "ip") || filled(&location, "latitude") {
        view.form_open = false;
    }
    view
}

/// `update_user_meta( $user, 'community-events-location', $location )`. The reference ignores its answer.
fn save_location(p: &ContentPorts, user: u64, location: &Value) {
    let user_type = MetaType::new("user").expect("the user meta type has a name");
    let _ignored = p.meta.update(
        &user_type,
        ObjectId(user),
        &MetaKey::from(SAVED_LOCATION),
        php_value(location),
        None,
    );
}

/// `wp_admin_get_dashboard_events( $timezone, $search )` for `user`, with the community events bound: on load
/// (`search` empty) the saved address is updated when the client's changed and the cache answers when it can, as
/// `wp_localize_community_events()` does; otherwise the events are fetched, and the location saved when its address
/// changed or for a search, as the `get-community-events` Ajax handler does. Then the view.
pub fn dashboard_events(
    p: &ContentPorts,
    user: u64,
    timezone: &str,
    search: &str,
) -> Result<EventsView, AdminError> {
    let events = require(&p.community_events, AREA)?;
    events_for(p, events.as_ref(), user, timezone, search)
}

fn events_for(
    p: &ContentPorts,
    community: &dyn CommunityEvents,
    user: u64,
    timezone: &str,
    search: &str,
) -> Result<EventsView, AdminError> {
    let mut saved = p.helpers.get_user_option(SAVED_LOCATION);
    // A `get_user_option` filter that died or threw ends the request here, as it would in PHP.
    checked(p, Ok(()))?;
    let initiated_by = if search.is_empty() { "app" } else { "user" };
    let mut response: Option<Value> = None;

    if initiated_by == "app" {
        let saved_ip = field(&saved, "ip").cloned();
        let current_ip = community.client_ip();
        if let (Some(saved_ip), Some(current_ip)) = (saved_ip, current_ip)
            && truthy(&saved_ip)
            && truthy(&Value::from(current_ip.as_str()))
            && Value::from(current_ip.as_str()) != saved_ip
            && let Value::Map(map) = &mut saved
        {
            map.insert("ip".to_owned(), Value::from(current_ip));
            save_location(p, user, &saved);
        }
        let cache = community.cached_events(user, &saved);
        if let Some(cache @ Value::Map(_)) = cache
            && field(&cache, "location").is_some()
            && field(&cache, "events").is_some()
        {
            response = Some(cache);
        }
    }

    let response = match response {
        Some(cached) => cached,
        None => match community.events(user, &saved, search, timezone) {
            Err(_) => Value::map([
                ("location", Value::Bool(false)),
                ("events", Value::List(Vec::new())),
                ("error", Value::Bool(true)),
            ]),
            // `get_events()` answers an array or a `WP_Error`.
            Ok(answer @ Value::Map(_)) => fetched(p, user, &saved, answer, search),
            Ok(_) => return Err(internal(p)),
        },
    };

    // As `_wp_admin_dashboard_format_events()`: `wp_timezone()` (its option hooks) before `time_format`.
    let site_timezone = p.helpers.site_timezone();
    let time_format = match p.options.get_option("time_format", None) {
        Ok(format) => option_text(&format.read()),
        Err(_) => return port_failed(p),
    };
    let formatted = format_events(
        p.helpers.as_ref(),
        &response_events(&response),
        &site_timezone,
        timezone,
        &time_format,
    );
    // A `wp_date` filter (or another helper's) that died or threw: the request ends with it.
    checked(p, Ok(events_view(&response, initiated_by, formatted)))
}

/// The fetched events: the location saved when its address changed or for a search, and an unknown location named
/// for a search, silent on load.
fn fetched(p: &ContentPorts, user: u64, saved: &Value, mut answer: Value, search: &str) -> Value {
    let new_ip = field(&answer, "location")
        .and_then(|l| field(l, "ip"))
        .cloned();
    let new_ip_filled = new_ip.as_ref().is_some_and(truthy);
    let saved_ip = field(saved, "ip");
    let ip_changed = (!saved_ip.is_some_and(truthy) && new_ip_filled)
        || (new_ip_filled && saved_ip.is_some_and(|old| new_ip.as_ref() != Some(old)));
    let search_given = truthy(&Value::from(search));
    if ip_changed || search_given {
        let location = answer.get("location").cloned().unwrap_or(Value::Null);
        save_location(p, user, &location);
    }
    if field(&answer, "error") == Some(&Value::from("no_location_available"))
        && let Value::Map(map) = &mut answer
    {
        if search_given {
            map.insert("unknownCity".to_owned(), Value::from(search));
        } else {
            map.shift_remove("error");
        }
    }
    answer
}

/// PHP's `(string)` of an option's value.
fn option_text(value: &HookValue) -> String {
    match value {
        HookValue::Null | HookValue::Bool(false) => String::new(),
        HookValue::Bool(true) => "1".to_owned(),
        HookValue::Int(i) => i.to_string(),
        HookValue::Float(f) => speedyspec_admin_content::php_float_string(*f),
        HookValue::Str(s) => s.clone(),
        HookValue::Bytes(b) => String::from_utf8_lossy(b).into_owned(),
        HookValue::Array(_) => "Array".to_owned(),
        HookValue::Opaque(_) => String::new(),
    }
}
